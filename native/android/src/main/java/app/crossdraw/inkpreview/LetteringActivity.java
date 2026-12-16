package app.crossdraw.inkpreview;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.ContentResolver;
import android.content.Intent;
import android.graphics.Bitmap;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.CancellationSignal;
import android.text.Editable;
import android.text.InputFilter;
import android.text.TextWatcher;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.SeekBar;
import android.widget.TextView;
import android.widget.Toast;
import android.window.OnBackInvokedDispatcher;
import java.io.IOException;
import java.lang.ref.WeakReference;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.concurrent.CancellationException;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionException;

public class LetteringActivity extends Activity {
    static final String EXTRA_KEYS = "app.crossdraw.inkpreview.extra.KEYS";
    static final String EXTRA_KIND = "app.crossdraw.inkpreview.extra.KIND";

    enum Kind {
        LETTERING(R.string.edit_lettering, R.string.lettering_copy, R.string.lettering_choose, R.string.lettering_none),
        CURVE(R.string.edit_curve_copy, R.string.curve_copy, R.string.curve_choose, R.string.curve_none),
        MASK(R.string.edit_mask, R.string.mask_copy, R.string.mask_choose, R.string.mask_none),
        LINK(R.string.edit_link_copy, R.string.link_copy, R.string.link_choose, R.string.link_none),
        IMAGE(R.string.edit_image_copy, R.string.image_copy, R.string.image_choose, R.string.image_none),
        LAYER(R.string.edit_layer_copy, R.string.layer_copy, R.string.layer_choose, R.string.layer_none);

        final int title, copy, choose, none;
        Kind(int title, int copy, int choose, int none) {
            this.title = title;
            this.copy = copy;
            this.choose = choose;
            this.none = none;
        }
    }

    private static final int OPEN = 1, SAVE = 2, REPLACE = 3;
    static final int SPLIT = 4, PANEL = 5;
    private static final int[] STEPS = {R.id.step_left, R.id.step_up, R.id.step_down, R.id.step_right};
    private static final int MAX_BYTES = 64 * 1024;
    private record Project(byte[] bytes, String[] layers) {}

    // Neither the source nor the history belongs in a saved-instance-state Binder transaction.
    private static final class Session {
        Uri source;
        Project project;
        int request;
        CompletableFuture<Project> transfer;
        CompletableFuture<byte[]> read;
        CancellationSignal signal;
        boolean selecting, confirmLeave, switching, replacing;
        int offset = -1;
        int control, snapFlags;
        int extraCopy;
        boolean choosingBlend;
        String text, error;
        int start, end;
        final ArrayDeque<String> undo = new ArrayDeque<>();
        final ArrayDeque<String> redo = new ArrayDeque<>();
        volatile InkEngine.LayerEdit attributes;

        // A background selection or save can outlive the window that started it.
        void release() {
            CompletableFuture<Project> pending = transfer;
            if (pending == null) close();
            else pending.whenComplete((project, failure) -> close());
        }

        private void close() {
            if (attributes != null) attributes.close();
        }
    }

    private Session session;
    private AlertDialog dialog;
    private EditText editor;
    private CheckBox enabled;
    private Button undo, redo, save, blend;
    private String[] modes;
    private boolean restoring, dragging;
    private Kind kind;
    private CurveView curve;
    private SeekBar opacity;
    private TextView percent;
    private String keys = ToolSettings.DEFAULT_KEYS;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        kind = Kind.valueOf(getIntent().getStringExtra(EXTRA_KIND));
        if (getIntent().hasExtra(EXTRA_KEYS)) keys = getIntent().getStringExtra(EXTRA_KEYS);
        setTitle(kind.title);
        session = (Session) getLastNonConfigurationInstance();
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::leave);
        }
        if (session == null) {
            session = new Session();
            if (state == null) pick(OPEN);
            else error(getString(R.string.ended));
            return;
        }
        if (session.transfer != null) observe();
        else if (session.error != null) error(session.error);
        else if (editing()) {
            edit();
            if (session.confirmLeave) leave();
            else if (session.switching) choose();
            else if (session.choosingBlend) chooseBlend();
        }
        else if (session.project != null) choose();
        else if (session.request == 0) error(getString(R.string.ended));
    }

    @Override public Object onRetainNonConfigurationInstance() {
        if (editor != null) {
            session.start = editor.getSelectionStart();
            session.end = editor.getSelectionEnd();
        }
        if (curve != null) {
            session.control = curve.selected();
            session.snapFlags = curve.snapFlags();
        }
        return session;
    }

    @Override protected void onDestroy() {
        if (dialog != null) dialog.dismiss();
        if (!isChangingConfigurations()) session.release();
        super.onDestroy();
    }

    private boolean editing() {
        return session.offset >= 0 && (kind == Kind.LETTERING || session.attributes != null);
    }

    private void pick(int request) {
        if (session.request != 0 || session.transfer != null) return;
        boolean create = request == SAVE || request == SPLIT || request == PANEL;
        Intent intent = new Intent(create ? Intent.ACTION_CREATE_DOCUMENT : Intent.ACTION_OPEN_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType(create ? "application/octet-stream" : request == REPLACE ? "image/png" : "*/*");
        if (create) {
            intent.putExtra(Intent.EXTRA_TITLE, getString(switch (request) {
                case SPLIT -> R.string.curve_split_copy;
                case PANEL -> R.string.panel_copy;
                default -> kind.copy;
            }));
        }
        session.request = request;
        try {
            startActivityForResult(intent, request);
        } catch (ActivityNotFoundException unavailable) {
            session.request = 0;
            error(getString(R.string.no_picker));
        }
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != session.request || (request != OPEN && request != SAVE && request != SPLIT && request != PANEL && request != REPLACE)) return;
        session.request = 0;
        if (result != RESULT_OK) {
            if (request == OPEN) finish();
            return;
        }
        Uri target = data == null ? null : data.getData();
        if (target == null) {
            error(getString(R.string.invalid_choice));
            return;
        }
        ContentResolver resolver = getApplicationContext().getContentResolver();
        if (request == OPEN) session.source = target;
        Uri source = session.source;
        Project project = session.project;
        int chosen = session.offset;
        String text = session.text;
        Kind mode = kind;
        InkEngine.LayerEdit edit = session.attributes;
        session.replacing = request == REPLACE;
        session.extraCopy = request == SPLIT || request == PANEL ? request : 0;
        if (request == OPEN || request == REPLACE) {
            CancellationSignal signal = new CancellationSignal();
            session.signal = signal;
            String expected = request == REPLACE && mode == Kind.LINK ? project.layers()[chosen + 4] : null;
            session.read = CompletableFuture.supplyAsync(() -> {
                try {
                    return ProjectFiles.openSelection(resolver, target, expected, signal);
                } catch (IOException failure) {
                    throw new CompletionException(failure);
                }
            });
            // Cancelling the read prevents a late provider response from mutating the editor.
            session.transfer = session.read.thenApplyAsync(bytes -> {
                try {
                    if (request == REPLACE) return edit.replacePng(bytes) ? project : null;
                    return new Project(bytes, switch (mode) {
                        case CURVE -> InkEngine.curveLayers(bytes);
                        case LINK -> InkEngine.linkedLayers(bytes);
                        case IMAGE -> InkEngine.imageLayers(bytes);
                        case MASK -> InkEngine.maskLayers(bytes);
                        case LAYER -> InkEngine.visibilityLayers(bytes);
                        case LETTERING -> InkEngine.textLayers(bytes);
                    });
                } catch (IOException failure) {
                    throw new CompletionException(failure);
                }
            });
            observe();
            return;
        }
        session.transfer = CompletableFuture.supplyAsync(() -> {
            try {
                byte[] bytes = switch (request) {
                    case SPLIT -> edit.splitCurve();
                    case PANEL -> edit.panelCopy();
                    default -> mode != Kind.LETTERING ? edit.save() : InkEngine.editLettering(
                        project.bytes(), project.layers()[chosen], project.layers()[chosen + 1], text);
                };
                ProjectFiles.saveCopy(resolver, source, target, bytes);
                return null;
            } catch (IOException failure) {
                throw new CompletionException(failure);
            }
        });
        observe();
    }

    private void select(int offset) {
        Session state = session;
        Project project = session.project;
        Kind mode = kind;
        session.offset = offset;
        session.selecting = true;
        session.transfer = CompletableFuture.supplyAsync(() -> {
            try {
                state.attributes = switch (mode) {
                    case CURVE -> new InkEngine.LayerEdit(offset / 5, project.bytes());
                    case LINK -> new InkEngine.LayerEdit(project.bytes(), offset / 5, project.layers()[offset + 4]);
                    case IMAGE -> new InkEngine.LayerEdit(project.bytes(), project.layers()[offset + 4]);
                    case LAYER -> new InkEngine.LayerEdit(project.bytes(), offset / 5);
                    case MASK -> new InkEngine.LayerEdit(project.bytes(), project.layers()[offset], project.layers()[offset + 1]);
                    case LETTERING -> throw new IllegalStateException("Text uses a separate editor");
                };
                return project;
            } catch (IOException failure) {
                throw new CompletionException(failure);
            }
        });
        observe();
    }

    private void observe() {
        AlertDialog.Builder builder = new AlertDialog.Builder(this)
            .setMessage(session.replacing ? R.string.opening_png
                : session.project == null || session.selecting ? R.string.opening : R.string.checking_copy)
            .setCancelable(false);
        WeakReference<LetteringActivity> owner = new WeakReference<>(this);
        CompletableFuture<byte[]> read = session.read;
        if (read != null) builder.setNegativeButton(R.string.cancel, null);
        dialog = builder.show();
        if (read != null) {
            CancellationSignal signal = session.signal;
            Button cancel = dialog.getButton(AlertDialog.BUTTON_NEGATIVE);
            cancel.setOnClickListener(v -> {
                if (read.cancel(false)) CompletableFuture.runAsync(signal::cancel);
            });
            read.whenComplete((bytes, error) -> {
                LetteringActivity active = owner.get();
                if (active != null) active.runOnUiThread(() -> {
                    if (!active.isDestroyed() && active.session.read == read)
                        active.dialog.getButton(AlertDialog.BUTTON_NEGATIVE).setEnabled(false);
                });
            });
        }
        session.transfer.whenComplete((project, error) -> {
            LetteringActivity active = owner.get();
            if (active != null) active.runOnUiThread(() -> active.complete(project, error));
        });
    }

    private void complete(Project project, Throwable failure) {
        if (isDestroyed() || isFinishing()) return;
        dialog.dismiss();
        session.transfer = null;
        session.read = null;
        session.signal = null;
        boolean selected = session.selecting;
        session.selecting = false;
        boolean replaced = session.replacing;
        session.replacing = false;
        int extraCopy = session.extraCopy;
        session.extraCopy = 0;
        if (failure != null) {
            Throwable cause = failure instanceof CompletionException ? failure.getCause() : failure;
            if (cause instanceof CancellationException) {
                if (!replaced) finish();
                else if (save == null) edit();
                return;
            }
            String detail = cause instanceof ProjectFiles.Problem problem ? getString(problem.reason) : cause.getLocalizedMessage();
            if (detail == null || detail.trim().isEmpty()) detail = getString(R.string.copy_unknown);
            if (selected) {
                session.offset = -1;
                error(detail);
                return;
            }
            if (replaced) error(getString(R.string.image_failure, detail));
            else error(session.project == null ? detail : getString(R.string.copy_failure, detail));
        } else if (replaced) {
            if (save == null) edit();
            else restoreImage();
            if (project == null) Toast.makeText(this, R.string.same_image, Toast.LENGTH_LONG).show();
        } else if (selected) edit();
        else if (project != null) {
            session.project = project;
            if (project.layers().length == 0) error(getString(kind.none));
            else choose();
        } else {
            int message = switch (extraCopy) {
                case SPLIT -> R.string.curve_split_ready;
                case PANEL -> R.string.panel_ready;
                default -> R.string.copy_ready;
            };
            Toast.makeText(this, message, Toast.LENGTH_LONG).show();
            if (extraCopy == 0) finish();
            else if (save == null) edit();
        }
    }

    private void error(String message) {
        if (dialog != null && dialog.isShowing()) dialog.dismiss();
        session.error = message == null || message.trim().isEmpty() ? getString(R.string.copy_unknown) : message;
        dialog = new AlertDialog.Builder(this).setTitle(R.string.file_error).setMessage(session.error)
            .setPositiveButton(R.string.ok, (d, which) -> closeError())
            .setOnCancelListener(d -> closeError()).show();
    }

    private void closeError() {
        session.error = null;
        if (save != null) return;
        if (editing()) edit();
        else if (session.project != null && session.project.layers().length > 0) choose();
        else finish();
    }

    private String label(int offset) {
        String[] fields = session.project.layers();
        if (kind == Kind.CURVE) {
            return getString(R.string.curve_choice, offset / 5 + 1, fields[offset + 2], fields[offset + 3], fields[offset + 4]);
        }
        if (kind == Kind.LINK) {
            return getString(R.string.link_choice, offset / 5 + 1, fields[offset + 2], fields[offset + 3],
                fields[offset + 4], fields[offset], fields[offset + 1]);
        }
        if (kind == Kind.IMAGE) {
            return getString(R.string.image_choice, offset / 5 + 1, fields[offset + 2], fields[offset + 3],
                fields[offset], fields[offset + 1]);
        }
        if (kind == Kind.LAYER) {
            boolean group = fields[offset].equals("group");
            boolean nested = fields[offset + 1].equals("nested");
            int type = group ? (nested ? R.string.nested_group : R.string.group_copy)
                : (nested ? R.string.nested_layer : R.string.single_layer);
            return getString(R.string.layer_choice, offset / 5 + 1, fields[offset + 2],
                getString(type), fields[offset + 3]);
        }
        return getString(R.string.lettering_layer, offset / 5 + 1, fields[offset + 2], fields[offset + 3]);
    }

    private void choose() {
        String[] fields = session.project.layers();
        String[] names = new String[fields.length / 5];
        for (int i = 0; i < names.length; i++) {
            int offset = i * 5;
            names[i] = kind == Kind.MASK
                ? getString(R.string.mask_layer, i + 1, fields[offset + 2], fields[offset + 3],
                    getString("true".equals(fields[offset + 4]) ? R.string.mask_on : R.string.mask_off))
                : label(offset);
        }
        session.switching = session.attributes != null;
        dialog = new AlertDialog.Builder(this).setTitle(kind.choose)
            .setNegativeButton(R.string.cancel, (d, which) -> cancelChoice())
            .setOnCancelListener(d -> cancelChoice())
            .setItems(names, (d, which) -> {
                if (session.switching) {
                    session.switching = false;
                    try {
                        session.attributes.select(which);
                        session.offset = which * 5;
                        if (kind == Kind.IMAGE) {
                            restoreImage();
                            findViewById(R.id.replace_png).requestFocus();
                        } else {
                            restoreControls();
                            enabled.requestFocus();
                        }
                    } catch (IOException problem) {
                        error(problem.getMessage());
                    }
                    return;
                }
                if (kind != Kind.LETTERING) {
                    select(which * 5);
                    return;
                }
                session.offset = which * 5;
                session.text = fields[session.offset + 4];
                session.start = session.end = session.text.length();
                edit();
            }).show();
    }

    private void cancelChoice() {
        if (!session.switching) finish();
        session.switching = false;
    }

    private void edit() {
        setContentView(R.layout.lettering);
        CaptionBar.apply(this);
        TextView title = findViewById(R.id.lettering_title);
        title.setText(label(session.offset));
        undo = findViewById(R.id.undo);
        redo = findViewById(R.id.redo);
        save = findViewById(R.id.save);
        findViewById(R.id.close_lettering).setOnClickListener(v -> leave());
        undo.setOnClickListener(v -> history(false));
        redo.setOnClickListener(v -> history(true));
        save.setOnClickListener(v -> pick(SAVE));
        if (kind != Kind.LETTERING) {
            findViewById(R.id.lettering).setVisibility(View.GONE);
            if (kind == Kind.CURVE) {
                View panel = findViewById(R.id.curve_panel);
                panel.setVisibility(View.VISIBLE);
                title.setLabelFor(R.id.curve_plot);
                curve = findViewById(R.id.curve_plot);
                try {
                    curve.bind(panel, session.attributes, session.control, session.snapFlags, active -> {
                        dragging = active;
                        update();
                    }, this::error);
                } catch (IOException problem) {
                    panel.setVisibility(View.GONE);
                    session.attributes.close();
                    session.attributes = null;
                    session.offset = -1;
                    curve = null;
                    save = null;
                    error(problem.getMessage());
                    return;
                }
                findViewById(R.id.curve_split).setOnClickListener(v -> pick(SPLIT));
                curve.requestFocus();
                update();
                return;
            }
            enabled = findViewById(R.id.mask_enabled);
            findViewById(R.id.attributes).setVisibility(View.VISIBLE);
            if (kind == Kind.LAYER || kind == Kind.IMAGE || kind == Kind.LINK) {
                Button change = findViewById(R.id.change_layer);
                if (kind != Kind.LINK) {
                    change.setVisibility(View.VISIBLE);
                    change.setOnClickListener(v -> choose());
                }
                if (kind == Kind.IMAGE || kind == Kind.LINK) {
                    enabled.setVisibility(View.GONE);
                    title.setLabelFor(R.id.replace_png);
                    change.setText(R.string.change_image);
                    findViewById(R.id.image_note).setVisibility(View.VISIBLE);
                    findViewById(R.id.image_preview).setVisibility(View.VISIBLE);
                    Button replace = findViewById(R.id.replace_png);
                    if (kind == Kind.LINK) {
                        TextView note = findViewById(R.id.image_note);
                        note.setText(R.string.link_note);
                    }
                    replace.setVisibility(View.VISIBLE);
                    replace.setOnClickListener(v -> pick(REPLACE));
                    restoreImage();
                    if (replace.isEnabled()) replace.requestFocus();
                    else undo.requestFocus();
                    return;
                }
                findViewById(R.id.layer_note).setVisibility(View.VISIBLE);
                findViewById(R.id.panel_note).setVisibility(View.VISIBLE);
                Button panel = findViewById(R.id.save_panel);
                panel.setVisibility(View.VISIBLE);
                panel.setOnClickListener(v -> pick(PANEL));
                setupOpacity();
                modes = new String[]{getString(R.string.blend_normal), getString(R.string.blend_multiply),
                    getString(R.string.blend_screen), getString(R.string.blend_darken), getString(R.string.blend_lighten)};
                blend = findViewById(R.id.copy_blend);
                blend.setVisibility(View.VISIBLE);
                blend.setOnClickListener(v -> chooseBlend());
                findViewById(R.id.step_left).setOnClickListener(v -> move(-1, 0));
                findViewById(R.id.step_up).setOnClickListener(v -> move(0, -1));
                findViewById(R.id.step_down).setOnClickListener(v -> move(0, 1));
                findViewById(R.id.step_right).setOnClickListener(v -> move(1, 0));
                for (int id : STEPS) findViewById(id).setOnKeyListener(this::stepKey);
            }
            title.setLabelFor(R.id.mask_enabled);
            enabled.setOnCheckedChangeListener((v, checked) -> {
                if (restoring) return;
                try {
                    session.attributes.setEnabled(checked);
                    update();
                } catch (IOException problem) {
                    restoreControls();
                    error(problem.getMessage());
                }
            });
            restoreControls();
            enabled.requestFocus();
            return;
        }
        editor = findViewById(R.id.lettering);
        title.setLabelFor(R.id.lettering);
        editor.setFilters(new InputFilter[]{(source, start, end, dest, from, to) -> {
            // Bound the undo snapshots without silently truncating a paste or splitting a surrogate.
            if (end - start <= MAX_BYTES - (dest.length() - (to - from))) return null;
            Toast.makeText(this, R.string.lettering_invalid, Toast.LENGTH_LONG).show();
            return dest.subSequence(from, to);
        }});
        editor.setText(session.text);
        editor.setSelection(session.start, session.end);
        editor.addTextChangedListener(new TextWatcher() {
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            public void onTextChanged(CharSequence s, int start, int before, int count) {}
            public void afterTextChanged(Editable value) {
                if (restoring || session.text.contentEquals(value)) return;
                if (session.undo.size() == 64) session.undo.removeFirst();
                session.undo.addLast(session.text);
                session.redo.clear();
                session.text = value.toString();
                update();
            }
        });
        update();
        editor.requestFocus();
    }

    // The listener only observes cancellation. SeekBar retains touch, click and accessibility handling.
    @android.annotation.SuppressLint("ClickableViewAccessibility")
    private void setupOpacity() {
        opacity = findViewById(R.id.copy_opacity);
        percent = findViewById(R.id.copy_percent);
        opacity.setKeyProgressIncrement(1);
        // SeekBar reports a cancelled drag through onStopTrackingTouch too.
        opacity.setOnTouchListener((v, event) -> {
            if (event.getActionMasked() == MotionEvent.ACTION_CANCEL) restoreControls();
            return false;
        });
        opacity.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onStartTrackingTouch(SeekBar bar) {
                dragging = true;
                update();
            }

            @Override public void onProgressChanged(SeekBar bar, int value, boolean user) {
                showPercent(value);
                if (user && !dragging) changeOpacity(value);
            }

            @Override public void onStopTrackingTouch(SeekBar bar) {
                dragging = false;
                changeOpacity(bar.getProgress());
            }
        });
    }

    private void showPercent(int value) {
        percent.setText(getString(R.string.percentage, getString(R.string.layer_opacity), value));
    }

    private void changeOpacity(int value) {
        try {
            // Returning to the original tick must preserve any fractional opacity in the source.
            if (Math.round(session.attributes.opacity() * 100) == value) {
                restoreControls();
                return;
            }
            session.attributes.setOpacity(value / 100.0);
            update();
        } catch (IOException problem) {
            restoreControls();
            error(problem.getMessage());
        }
    }

    private void restoreImage() {
        String[] fields = session.project.layers();
        TextView title = findViewById(R.id.lettering_title);
        title.setText(label(session.offset));
        ImageView preview = findViewById(R.id.image_preview);
        preview.setContentDescription(title.getText());
        int width = Integer.parseInt(fields[session.offset]);
        int height = Integer.parseInt(fields[session.offset + 1]);
        // Bound the preview texture even for very wide sources. Keep full straight RGBA in the editor.
        int step = (Math.max(width, height) + 1023) / 1024;
        int w = (width + step - 1) / step, h = (height + step - 1) / step;
        try {
            if (kind == Kind.LINK) {
                Button replace = findViewById(R.id.replace_png);
                boolean refreshed = modified();
                replace.setText(refreshed ? getString(R.string.link_ready)
                    : getString(R.string.link_pick, fields[session.offset + 4]));
                if (refreshed && replace.hasFocus()) {
                    update();
                    undo.requestFocus();
                }
                replace.setEnabled(!refreshed);
            }
            byte[] pixels = session.attributes.imageRgba();
            int[] colors = new int[w * h];
            for (int y = 0; y < h; y++) {
                for (int x = 0; x < w; x++) {
                    int i = (y * width + x) * step * 4;
                    colors[y * w + x] = (pixels[i + 3] << 24) | ((pixels[i] & 255) << 16)
                        | ((pixels[i + 1] & 255) << 8) | (pixels[i + 2] & 255);
                }
            }
            preview.setImageBitmap(Bitmap.createBitmap(colors, w, h, Bitmap.Config.ARGB_8888));
        } catch (IOException failure) {
            preview.setImageDrawable(null);
            error(failure.getMessage());
        }
        update();
    }

    private boolean stepKey(View view, int key, KeyEvent event) {
        // D-pad users need directional focus traversal to leave the button row.
        if (event.isFromSource(InputDevice.SOURCE_DPAD)
            || (!event.hasNoModifiers() && !event.hasModifiers(KeyEvent.META_SHIFT_ON))) return false;
        int dx = key == KeyEvent.KEYCODE_DPAD_LEFT ? -1 : key == KeyEvent.KEYCODE_DPAD_RIGHT ? 1 : 0;
        int dy = key == KeyEvent.KEYCODE_DPAD_UP ? -1 : key == KeyEvent.KEYCODE_DPAD_DOWN ? 1 : 0;
        if (dx == 0 && dy == 0) return false;
        if (event.getAction() == KeyEvent.ACTION_DOWN) {
            int step = event.isShiftPressed() ? 10 : 1;
            move(dx * step, dy * step);
        }
        return true;
    }

    private void move(int dx, int dy) {
        if (dragging || session.transfer != null || session.request != 0) return;
        try {
            if (session.attributes.translate(dx, dy)) restoreControls();
        } catch (IOException problem) {
            error(problem.getMessage());
        }
    }

    private void showPosition() throws IOException {
        double[] xy = session.attributes.position();
        boolean available = session.attributes.canTranslate();
        TextView position = findViewById(R.id.layer_position);
        TextView help = findViewById(R.id.layer_move_help);
        View steps = findViewById(R.id.layer_steps);
        if (!available && steps.hasFocus()) enabled.requestFocus();
        steps.setVisibility(available ? View.VISIBLE : View.GONE);
        help.setVisibility(View.VISIBLE);
        help.setText(available ? R.string.layer_move_help : R.string.move_unavailable);
        position.setVisibility(xy.length == 0 ? View.GONE : View.VISIBLE);
        if (xy.length != 0) {
            java.text.NumberFormat number = java.text.NumberFormat.getNumberInstance(
                getResources().getConfiguration().getLocales().get(0));
            number.setMaximumFractionDigits(6);
            position.setText(getString(R.string.layer_position, number.format(xy[0]), number.format(xy[1])));
        }
    }

    private void chooseBlend() {
        int mode;
        try {
            mode = session.attributes.blendMode();
        } catch (IOException problem) {
            session.choosingBlend = false;
            error(problem.getMessage());
            return;
        }
        session.choosingBlend = true;
        dialog = new AlertDialog.Builder(this).setTitle(R.string.blend_mode)
            .setNegativeButton(R.string.cancel, (d, index) -> session.choosingBlend = false)
            .setOnCancelListener(d -> session.choosingBlend = false)
            .setSingleChoiceItems(modes, mode, (d, index) -> {
                session.choosingBlend = false;
                d.dismiss();
                try {
                    session.attributes.setBlendMode(index);
                    restoreControls();
                } catch (IOException problem) {
                    error(problem.getMessage());
                }
            }).show();
    }

    private void restoreControls() {
        restoring = true;
        try {
            enabled.setChecked(session.attributes.enabled());
            if (kind == Kind.LAYER) {
                TextView title = findViewById(R.id.lettering_title);
                title.setText(label(session.offset));
                enabled.setText(session.project.layers()[session.offset].equals("group")
                    ? R.string.show_group : R.string.show_layer);
                int mode = session.attributes.blendMode();
                if (mode < 0 && blend.hasFocus()) enabled.requestFocus();
                blend.setText(mode < 0 ? getString(R.string.no_blend)
                    : getString(R.string.copy_blend_value, getString(R.string.blend_mode), modes[mode]));
                showPosition();
                double value = session.attributes.opacity();
                if (value < 0 && opacity.hasFocus()) enabled.requestFocus();
                opacity.setVisibility(value < 0 ? View.GONE : View.VISIBLE);
                percent.setVisibility(View.VISIBLE);
                if (value < 0) percent.setText(R.string.no_opacity);
                else {
                    opacity.setProgress((int) Math.round(value * 100));
                    java.text.NumberFormat format = java.text.NumberFormat.getPercentInstance();
                    format.setMaximumFractionDigits(3);
                    percent.setText(getString(R.string.copy_opacity_value, getString(R.string.layer_opacity), format.format(value)));
                }
            }
        } catch (IOException problem) {
            error(problem.getMessage());
            return;
        } finally {
            restoring = false;
        }
        update();
    }

    private boolean modified() throws IOException {
        if (kind != Kind.LETTERING) return session.attributes.modified();
        return !session.text.equals(session.project.layers()[session.offset + 4]);
    }

    private void update() {
        String text = session.text;
        boolean valid = kind != Kind.LETTERING || (StandardCharsets.UTF_8.newEncoder().canEncode(text)
            && text.getBytes(StandardCharsets.UTF_8).length <= MAX_BYTES
            && text.chars().noneMatch(c -> Character.isISOControl(c) && c != '\t' && c != '\n'));
        if (editor != null) editor.setError(valid ? null : getString(R.string.lettering_invalid));
        try {
            if (kind == Kind.LAYER) {
                enabled.setEnabled(!dragging);
                findViewById(R.id.save_panel).setEnabled(!dragging);
                blend.setEnabled(!dragging && session.attributes.blendMode() >= 0);
                boolean movable = !dragging && findViewById(R.id.layer_steps).getVisibility() == View.VISIBLE;
                for (int id : STEPS) findViewById(id).setEnabled(movable);
                findViewById(R.id.change_layer).setEnabled(!dragging);
                findViewById(R.id.close_lettering).setEnabled(!dragging);
            }
            if (curve != null) findViewById(R.id.curve_split).setEnabled(!dragging);
            undo.setEnabled(!dragging && (kind != Kind.LETTERING ? session.attributes.canUndo() : !session.undo.isEmpty()));
            redo.setEnabled(!dragging && (kind != Kind.LETTERING ? session.attributes.canRedo() : !session.redo.isEmpty()));
            save.setEnabled(!dragging && valid && modified());
        } catch (IOException problem) {
            undo.setEnabled(false);
            redo.setEnabled(false);
            save.setEnabled(false);
            error(problem.getMessage());
        }
    }

    private void history(boolean forward) {
        Button action = forward ? redo : undo;
        if (!action.isEnabled()) return;
        boolean focused = action.hasFocus();
        boolean saveFocused = save.hasFocus();
        if (kind != Kind.LETTERING) {
            try {
                int row = session.attributes.step(forward);
                if (kind == Kind.LAYER) session.offset = row * 5;
                if (kind == Kind.CURVE) {
                    if (row >= 0) curve.refresh(row);
                    update();
                } else if (kind == Kind.IMAGE || kind == Kind.LINK) restoreImage();
                else restoreControls();
            } catch (IOException problem) {
                error(problem.getMessage());
                return;
            }
        } else {
            restoring = true;
            (forward ? session.undo : session.redo).addLast(session.text);
            session.text = (forward ? session.redo : session.undo).removeLast();
            editor.setText(session.text);
            editor.setSelection(session.text.length());
            restoring = false;
            update();
        }
        if ((focused && !action.isEnabled()) || (saveFocused && !save.isEnabled()))
            (forward ? undo : redo).requestFocus();
    }

    @Override public boolean dispatchKeyEvent(KeyEvent event) {
        int key = event.getKeyCode();
        int action = MainActivity.historyAction(keys, event);
        if (save != null && event.isCtrlPressed() && !event.isAltPressed() && !event.isMetaPressed()
            && !event.isFunctionPressed() && !event.isSymPressed() && (action >= 0 || key == KeyEvent.KEYCODE_S)) {
            if (event.getAction() == KeyEvent.ACTION_DOWN && event.getRepeatCount() == 0
                && session.transfer == null && session.request == 0) {
                if (key == KeyEvent.KEYCODE_S) {
                    if (save.isEnabled()) pick(SAVE);
                } else history(action != 0);
            }
            return true;
        }
        if (key == KeyEvent.KEYCODE_ESCAPE || (Build.VERSION.SDK_INT < 33 && key == KeyEvent.KEYCODE_BACK)) {
            if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) leave();
            return true;
        }
        return super.dispatchKeyEvent(event);
    }

    @Override protected void onPause() {
        if (curve != null) curve.cancel();
        super.onPause();
    }

    private void leave() {
        if (curve != null && dragging) {
            curve.cancel();
            return;
        }
        if (session.transfer != null || dragging) return;
        try {
            if (save == null || !modified()) {
                finish();
                return;
            }
        } catch (IOException problem) {
            error(problem.getMessage());
            return;
        }
        session.confirmLeave = true;
        dialog = new AlertDialog.Builder(this).setMessage(R.string.leave)
            .setNegativeButton(R.string.cancel, (d, which) -> session.confirmLeave = false)
            .setOnCancelListener(d -> session.confirmLeave = false)
            .setPositiveButton(R.string.discard, (d, which) -> finish()).show();
    }
}
