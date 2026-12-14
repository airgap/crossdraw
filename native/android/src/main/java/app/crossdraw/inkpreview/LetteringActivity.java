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
import android.widget.Button;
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
    private static final int OPEN = 1, SAVE = 2;
    private static final int MAX_BYTES = 64 * 1024;
    private record Project(byte[] bytes, String[] layers) {}

    // Neither the source nor the history belongs in a saved-instance-state Binder transaction.
    private static final class Session {
        Uri source;
        Project project;
        int request;
        CompletableFuture<Project> transfer;
        int offset = -1;
        String text, error;
        int start, end;
        final ArrayDeque<String> undo = new ArrayDeque<>();
        final ArrayDeque<String> redo = new ArrayDeque<>();
    }

    private Session session;
    private AlertDialog dialog;
    private EditText editor;
    private Button undo, redo, save;
    private boolean restoring;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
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
            if (session.offset >= 0) edit();
            error(session.error);
        } else if (session.offset >= 0) edit();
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
        super.onDestroy();
    }

    private void pick(int request) {
        if (session.request != 0 || session.transfer != null) return;
        Intent intent = new Intent(request == OPEN ? Intent.ACTION_OPEN_DOCUMENT : Intent.ACTION_CREATE_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE).setType(request == OPEN ? "*/*" : "application/octet-stream");
        if (request == SAVE) intent.putExtra(Intent.EXTRA_TITLE, getString(R.string.lettering_copy));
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
        session.transfer = CompletableFuture.supplyAsync(() -> {
            try {
                if (request == OPEN) {
                    byte[] bytes = ProjectFiles.open(resolver, source);
                    return new Project(bytes, InkEngine.textLayers(bytes));
                }
                byte[] bytes = InkEngine.editLettering(project.bytes(), project.layers()[chosen],
                    project.layers()[chosen + 1], text);
                ProjectFiles.saveCopy(resolver, source, target, bytes);
                return null;
            } catch (IOException failure) {
                throw new CompletionException(failure);
            }
        });
        observe();
    }

    private void observe() {
        dialog = new AlertDialog.Builder(this)
            .setMessage(session.project == null ? R.string.opening : R.string.saving_copy)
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
        if (failure != null) {
            Throwable cause = failure instanceof CompletionException ? failure.getCause() : failure;
            String detail = cause instanceof ProjectFiles.Problem problem ? getString(problem.reason) : cause.getLocalizedMessage();
            if (session.project != null && editor == null) edit();
            error(session.project == null ? detail : getString(R.string.copy_failure, detail));
        } else if (project != null) {
            session.project = project;
            if (project.layers().length == 0) error(getString(R.string.lettering_none));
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
        if (editor == null) finish();
    }

    private String label(int offset) {
        String[] fields = session.project.layers();
        return getString(R.string.lettering_layer, offset / 5 + 1, fields[offset + 2], fields[offset + 3]);
    }

    private void choose() {
        String[] fields = session.project.layers();
        String[] names = new String[fields.length / 5];
        for (int i = 0; i < names.length; i++) names[i] = label(i * 5);
        dialog = new AlertDialog.Builder(this).setTitle(R.string.lettering_choose)
            .setNegativeButton(R.string.cancel, (d, which) -> finish())
            .setOnCancelListener(d -> finish())
            .setItems(names, (d, which) -> {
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
        editor = findViewById(R.id.lettering);
        undo = findViewById(R.id.undo);
        redo = findViewById(R.id.redo);
        save = findViewById(R.id.save);
        findViewById(R.id.close_lettering).setOnClickListener(v -> leave());
        undo.setOnClickListener(v -> history(false));
        redo.setOnClickListener(v -> history(true));
        save.setOnClickListener(v -> pick(SAVE));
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
        return !session.text.equals(session.project.layers()[session.offset + 4]);
    }

    private void update() {
        String text = session.text;
        boolean valid = StandardCharsets.UTF_8.newEncoder().canEncode(text)
            && text.getBytes(StandardCharsets.UTF_8).length <= MAX_BYTES
            && text.chars().noneMatch(c -> Character.isISOControl(c) && c != '\t' && c != '\n');
        editor.setError(valid ? null : getString(R.string.lettering_invalid));
        undo.setEnabled(!session.undo.isEmpty());
        redo.setEnabled(!session.redo.isEmpty());
        save.setEnabled(valid && modified());
    }

    private void history(boolean forward) {
        ArrayDeque<String> from = forward ? session.redo : session.undo;
        if (from.isEmpty()) return;
        boolean focused = (forward ? redo : undo).hasFocus();
        (forward ? session.undo : session.redo).addLast(session.text);
        session.text = from.removeLast();
        restoring = true;
        editor.setText(session.text);
        editor.setSelection(session.text.length());
        restoring = false;
        update();
        if (focused && from.isEmpty()) (forward ? undo : redo).requestFocus();
    }

    @Override public boolean dispatchKeyEvent(KeyEvent event) {
        int key = event.getKeyCode();
        if (editor != null && event.isCtrlPressed() && !event.isAltPressed() && !event.isMetaPressed()
            && (key == KeyEvent.KEYCODE_Z || key == KeyEvent.KEYCODE_Y || key == KeyEvent.KEYCODE_S)) {
            if (event.getAction() == KeyEvent.ACTION_DOWN && event.getRepeatCount() == 0) {
                if (key == KeyEvent.KEYCODE_S) {
                    if (save.isEnabled()) pick(SAVE);
                } else history(key == KeyEvent.KEYCODE_Y || event.isShiftPressed());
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
        if (editor == null || !modified()) finish();
        else dialog = new AlertDialog.Builder(this).setMessage(R.string.leave)
            .setNegativeButton(R.string.cancel, null)
            .setPositiveButton(R.string.discard, (d, which) -> finish()).show();
    }
}
