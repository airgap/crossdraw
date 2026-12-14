package app.crossdraw.inkpreview;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.ContentResolver;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.text.Editable;
import android.text.InputFilter;
import android.text.TextWatcher;
import android.view.KeyEvent;
import android.view.View;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.TextView;
import android.widget.Toast;
import android.window.OnBackInvokedDispatcher;
import java.io.IOException;
import java.lang.ref.WeakReference;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionException;

public class LetteringActivity extends Activity {
    static final String EXTRA_KEYS = "app.crossdraw.inkpreview.extra.KEYS";
    static final String EXTRA_MASK = "app.crossdraw.inkpreview.extra.MASK";
    private static final int OPEN = 1, SAVE = 2;
    private static final int MAX_BYTES = 64 * 1024;
    private record Project(byte[] bytes, String[] layers) {}

    // Neither the source nor the history belongs in a saved-instance-state Binder transaction.
    private static final class Session {
        Uri source;
        Project project;
        int request;
        CompletableFuture<Project> transfer;
        boolean selecting, confirmLeave;
        int offset = -1;
        String text, error;
        int start, end;
        final ArrayDeque<String> undo = new ArrayDeque<>();
        final ArrayDeque<String> redo = new ArrayDeque<>();
        volatile InkEngine.Mask mask;

        // A background selection or save can outlive the window that started it.
        void release() {
            CompletableFuture<Project> pending = transfer;
            if (pending == null) close();
            else pending.whenComplete((project, failure) -> close());
        }

        private void close() {
            if (mask != null) mask.close();
        }
    }

    private Session session;
    private AlertDialog dialog;
    private EditText editor;
    private CheckBox enabled;
    private Button undo, redo, save;
    private boolean restoring;
    private boolean mask;
    private String keys = ToolSettings.DEFAULT_KEYS;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        mask = getIntent().getBooleanExtra(EXTRA_MASK, false);
        if (getIntent().hasExtra(EXTRA_KEYS)) keys = getIntent().getStringExtra(EXTRA_KEYS);
        if (mask) setTitle(R.string.edit_mask);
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
        else if (session.error != null) {
            if (editing()) edit();
            error(session.error);
        } else if (editing()) {
            edit();
            if (session.confirmLeave) leave();
        }
        else if (session.project != null) choose();
        else if (session.request == 0) error(getString(R.string.ended));
    }

    @Override public Object onRetainNonConfigurationInstance() {
        if (editor != null) {
            session.start = editor.getSelectionStart();
            session.end = editor.getSelectionEnd();
        }
        return session;
    }

    @Override protected void onDestroy() {
        if (dialog != null) dialog.dismiss();
        if (!isChangingConfigurations()) session.release();
        super.onDestroy();
    }

    private boolean editing() {
        return session.offset >= 0 && (!mask || session.mask != null);
    }

    private void pick(int request) {
        if (session.request != 0 || session.transfer != null) return;
        Intent intent = new Intent(request == OPEN ? Intent.ACTION_OPEN_DOCUMENT : Intent.ACTION_CREATE_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE).setType(request == OPEN ? "*/*" : "application/octet-stream");
        if (request == SAVE) {
            intent.putExtra(Intent.EXTRA_TITLE, getString(mask ? R.string.mask_copy : R.string.lettering_copy));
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
        if (request != session.request || (request != OPEN && request != SAVE)) return;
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
        boolean masks = mask;
        InkEngine.Mask edit = session.mask;
        session.transfer = CompletableFuture.supplyAsync(() -> {
            try {
                if (request == OPEN) {
                    byte[] bytes = ProjectFiles.open(resolver, source);
                    return new Project(bytes, masks ? InkEngine.maskLayers(bytes) : InkEngine.textLayers(bytes));
                }
                byte[] bytes = masks
                    ? edit.save()
                    : InkEngine.editLettering(project.bytes(), project.layers()[chosen], project.layers()[chosen + 1], text);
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
        String board = project.layers()[offset], layer = project.layers()[offset + 1];
        session.offset = offset;
        session.selecting = true;
        session.transfer = CompletableFuture.supplyAsync(() -> {
            try {
                state.mask = new InkEngine.Mask(project.bytes(), board, layer);
                return project;
            } catch (IOException failure) {
                throw new CompletionException(failure);
            }
        });
        observe();
    }

    private void observe() {
        dialog = new AlertDialog.Builder(this)
            .setMessage(session.project == null || session.selecting ? R.string.opening : R.string.saving_copy)
            .setCancelable(false).show();
        WeakReference<LetteringActivity> owner = new WeakReference<>(this);
        session.transfer.whenComplete((project, error) -> {
            LetteringActivity active = owner.get();
            if (active != null) active.runOnUiThread(() -> active.complete(project, error));
        });
    }

    private void complete(Project project, Throwable failure) {
        if (isDestroyed() || isFinishing()) return;
        dialog.dismiss();
        session.transfer = null;
        boolean selected = session.selecting;
        session.selecting = false;
        if (failure != null) {
            Throwable cause = failure instanceof CompletionException ? failure.getCause() : failure;
            String detail = cause instanceof ProjectFiles.Problem problem ? getString(problem.reason) : cause.getLocalizedMessage();
            if (selected) {
                session.offset = -1;
                error(detail);
                return;
            }
            if (session.project != null && save == null) edit();
            error(session.project == null ? detail : getString(R.string.copy_failure, detail));
        } else if (selected) edit();
        else if (project != null) {
            session.project = project;
            if (project.layers().length == 0) error(getString(mask ? R.string.mask_none : R.string.lettering_none));
            else choose();
        } else {
            Toast.makeText(this, R.string.copy_ready, Toast.LENGTH_LONG).show();
            finish();
        }
    }

    private void error(String message) {
        session.error = message;
        dialog = new AlertDialog.Builder(this).setTitle(R.string.file_error).setMessage(message)
            .setPositiveButton(R.string.ok, (d, which) -> closeError())
            .setOnCancelListener(d -> closeError()).show();
    }

    private void closeError() {
        session.error = null;
        if (save == null) finish();
    }

    private String label(int offset) {
        String[] fields = session.project.layers();
        return getString(R.string.lettering_layer, offset / 5 + 1, fields[offset + 2], fields[offset + 3]);
    }

    private void choose() {
        String[] fields = session.project.layers();
        String[] names = new String[fields.length / 5];
        for (int i = 0; i < names.length; i++) {
            int offset = i * 5;
            names[i] = mask
                ? getString(R.string.mask_layer, i + 1, fields[offset + 2], fields[offset + 3],
                    getString("true".equals(fields[offset + 4]) ? R.string.mask_on : R.string.mask_off))
                : label(offset);
        }
        dialog = new AlertDialog.Builder(this).setTitle(mask ? R.string.mask_choose : R.string.lettering_choose)
            .setNegativeButton(R.string.cancel, (d, which) -> finish())
            .setOnCancelListener(d -> finish())
            .setItems(names, (d, which) -> {
                if (mask) {
                    select(which * 5);
                    return;
                }
                session.offset = which * 5;
                session.text = fields[session.offset + 4];
                session.start = session.end = session.text.length();
                edit();
            }).show();
    }

    private void edit() {
        setContentView(R.layout.lettering);
        TextView title = findViewById(R.id.lettering_title);
        title.setText(label(session.offset));
        undo = findViewById(R.id.undo);
        redo = findViewById(R.id.redo);
        save = findViewById(R.id.save);
        findViewById(R.id.close_lettering).setOnClickListener(v -> leave());
        undo.setOnClickListener(v -> history(false));
        redo.setOnClickListener(v -> history(true));
        save.setOnClickListener(v -> pick(SAVE));
        if (mask) {
            findViewById(R.id.lettering).setVisibility(View.GONE);
            enabled = findViewById(R.id.mask_enabled);
            enabled.setVisibility(View.VISIBLE);
            title.setLabelFor(R.id.mask_enabled);
            enabled.setChecked(session.mask.enabled());
            enabled.setOnCheckedChangeListener((v, checked) -> {
                if (restoring) return;
                session.mask.setEnabled(checked);
                update();
            });
            update();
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

    private boolean modified() {
        if (mask) return session.mask.modified();
        return !session.text.equals(session.project.layers()[session.offset + 4]);
    }

    private void update() {
        String text = session.text;
        boolean valid = mask || (StandardCharsets.UTF_8.newEncoder().canEncode(text)
            && text.getBytes(StandardCharsets.UTF_8).length <= MAX_BYTES
            && text.chars().noneMatch(c -> Character.isISOControl(c) && c != '\t' && c != '\n'));
        if (editor != null) editor.setError(valid ? null : getString(R.string.lettering_invalid));
        undo.setEnabled(mask ? session.mask.canUndo() : !session.undo.isEmpty());
        redo.setEnabled(mask ? session.mask.canRedo() : !session.redo.isEmpty());
        save.setEnabled(valid && modified());
    }

    private void history(boolean forward) {
        Button action = forward ? redo : undo;
        if (!action.isEnabled()) return;
        boolean focused = action.hasFocus();
        restoring = true;
        if (mask) {
            if (forward) session.mask.redo();
            else session.mask.undo();
            enabled.setChecked(session.mask.enabled());
        } else {
            (forward ? session.undo : session.redo).addLast(session.text);
            session.text = (forward ? session.redo : session.undo).removeLast();
            editor.setText(session.text);
            editor.setSelection(session.text.length());
        }
        restoring = false;
        update();
        if (focused && !action.isEnabled()) (forward ? undo : redo).requestFocus();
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

    private void leave() {
        if (session.transfer != null) return;
        if (save == null || !modified()) {
            finish();
            return;
        }
        session.confirmLeave = true;
        dialog = new AlertDialog.Builder(this).setMessage(R.string.leave)
            .setNegativeButton(R.string.cancel, (d, which) -> session.confirmLeave = false)
            .setOnCancelListener(d -> session.confirmLeave = false)
            .setPositiveButton(R.string.discard, (d, which) -> finish()).show();
    }
}
