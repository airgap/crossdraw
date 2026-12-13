package app.crossdraw.inkpreview;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.ContentResolver;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.window.OnBackInvokedDispatcher;
import android.view.KeyEvent;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.Toast;
import android.widget.ToggleButton;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionException;

public final class MainActivity extends Activity {
    private static final int OPEN = 1;
    private static final int COPY = 2;

    // The picker and provider can outlive this Activity during a rotation.
    private static final class Session {
        final InkEngine engine = new InkEngine();
        Uri source;
        boolean imported;
        int request;
        long revision;
        Uri target;
        CompletableFuture<byte[]> transfer;
    }

    private Session session;
    private InkEngine engine;
    private AlertDialog progress;
    private InkView surface;
    private Button undo, redo, save, reopen;
    private File preview;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        preview = new File(getFilesDir(), "preview.crow");
        session = (Session) getLastNonConfigurationInstance();
        boolean fresh = session == null;
        if (fresh) session = new Session();
        engine = session.engine;

        LinearLayout page = new LinearLayout(this);
        page.setOrientation(LinearLayout.VERTICAL);
        page.setBackgroundColor(0xff202632);
        page.setFitsSystemWindows(true);
        LinearLayout toolbar = new LinearLayout(this);
        page.addView(toolbar, ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        undo = button(toolbar, "Undo", () -> history(false));
        redo = button(toolbar, "Redo", () -> history(true));
        ToggleButton eraser = new ToggleButton(this);
        eraser.setTextOff("Eraser");
        eraser.setTextOn("Eraser on");
        eraser.setContentDescription("Whole-stroke eraser");
        eraser.setChecked(engine.eraser);
        eraser.setAllCaps(false);
        eraser.setOnCheckedChangeListener((button, checked) -> engine.eraser = checked);
        toolbar.addView(eraser, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        if (getResources().getConfiguration().screenWidthDp < 680) {
            toolbar = new LinearLayout(this);
            page.addView(toolbar, ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        }
        save = button(toolbar, "Save", () -> save(false));
        reopen = button(toolbar, "Reopen", this::reopen);
        button(toolbar, "Open", () -> pick(OPEN));
        button(toolbar, "Save Copy", () -> pick(COPY));
        surface = new InkView(this, engine, () -> update(true));
        page.addView(surface, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        setContentView(page);
        update(engine.modified);
        if (fresh && preview.exists()) load();
        if (session.transfer != null) observeTransfer();
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::leave);
        }
    }

    private Button button(LinearLayout toolbar, String label, Runnable action) {
        Button button = new Button(this);
        button.setText(label);
        button.setAllCaps(false);
        button.setOnClickListener(view -> action.run());
        toolbar.addView(button, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        return button;
    }

    private void update(boolean modified) {
        engine.modified = modified;
        undo.setEnabled(engine.canUndo());
        redo.setEnabled(engine.canRedo());
        save.setEnabled(modified && !engine.loadFailed);
        reopen.setEnabled(preview.exists());
        surface.refresh();
    }

    private void history(boolean forward) {
        if (surface.hasInput()) {
            if (!forward) surface.cancelInput();
            return;
        }
        if (forward ? !engine.canRedo() : !engine.canUndo()) return;
        if (forward) engine.redo();
        else engine.undo();
        update(true);
    }

    private void save(boolean closeAfter) {
        if (!surface.finishInput() || !save.isEnabled()) return;
        if (session.imported && preview.exists()) {
            new AlertDialog.Builder(this)
                .setMessage("Replace your private drawing with this project? The original file stays unchanged.")
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Replace", (dialog, which) -> writePrivate(closeAfter))
                .show();
        } else {
            writePrivate(closeAfter);
        }
    }

    private void writePrivate(boolean closeAfter) {
        File pending = new File(getFilesDir(), "preview.crow.tmp");
        try {
            byte[] data = engine.encode();
            try (FileOutputStream out = new FileOutputStream(pending)) {
                out.write(data);
                out.getFD().sync();
            }
            try (InputStream input = Files.newInputStream(pending.toPath())) {
                ProjectFiles.verify(input, data);
            }
            Files.move(pending.toPath(), preview.toPath(), StandardCopyOption.ATOMIC_MOVE);
            session.imported = false;
            update(false);
            Toast.makeText(this, "Saved in Ink Preview", Toast.LENGTH_SHORT).show();
            if (closeAfter) finish();
        } catch (IOException error) {
            Toast.makeText(this, "Save failed: " + error.getMessage(), Toast.LENGTH_LONG).show();
        }
    }

    private void reopen() {
        if (!surface.finishInput()) return;
        if (!engine.modified) {
            load();
            return;
        }
        new AlertDialog.Builder(this)
            .setMessage("Discard edits and reopen your saved drawing?")
            .setNegativeButton("Cancel", null)
            .setPositiveButton("Reopen", (dialog, which) -> load())
            .show();
    }

    private void load() {
        try (InputStream input = Files.newInputStream(preview.toPath())) {
            engine.decode(ProjectFiles.read(input));
            session.source = null;
            session.imported = false;
            engine.loadFailed = false;
            update(false);
        } catch (IOException error) {
            engine.loadFailed = true;
            save.setEnabled(false);
            new AlertDialog.Builder(this)
                .setTitle("Cannot open saved drawing")
                .setMessage(error.getMessage() + "\nSaving is disabled to protect the file.")
                .setPositiveButton("OK", null)
                .show();
        }
    }

    private void pick(int request) {
        if (!surface.finishInput() || session.request != 0) return;
        if (request == OPEN && engine.modified) {
            new AlertDialog.Builder(this)
                .setMessage("Discard unsaved edits if the selected drawing opens successfully?")
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Open", (dialog, which) -> launchPicker(OPEN))
                .show();
        } else {
            launchPicker(request);
        }
    }

    private void launchPicker(int request) {
        Intent intent = new Intent(request == COPY ? Intent.ACTION_CREATE_DOCUMENT : Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType(request == COPY ? "application/octet-stream" : "*/*");
        if (request == COPY) intent.putExtra(Intent.EXTRA_TITLE, "Drawing copy.crow");
        session.request = request;
        session.revision = engine.revision();
        try {
            startActivityForResult(intent, request);
        } catch (ActivityNotFoundException error) {
            session.request = 0;
            showError("No system document picker is available.");
        }
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != OPEN && request != COPY) return;
        if (session.request != request) {
            showError("The drawing session ended. Please choose the file again.");
            return;
        }
        if (result != RESULT_OK) {
            session.request = 0;
            return;
        }
        Uri target = data == null ? null : data.getData();
        if (target == null || surface.hasInput() || session.revision != engine.revision()) {
            session.request = 0;
            showError("The selection is no longer valid. Please try again.");
            return;
        }
        byte[] snapshot;
        try {
            snapshot = request == COPY ? engine.encode() : null;
        } catch (IOException error) {
            session.request = 0;
            showError(error.getMessage());
            return;
        }
        ContentResolver resolver = getApplicationContext().getContentResolver();
        Uri source = session.source;
        session.target = target;
        session.transfer = CompletableFuture.supplyAsync(() -> {
            try {
                if (request == OPEN) return ProjectFiles.open(resolver, target);
                ProjectFiles.saveCopy(resolver, source, target, snapshot);
                return null;
            } catch (IOException error) {
                throw new CompletionException(error);
            }
        });
        observeTransfer();
    }

    private void observeTransfer() {
        boolean opening = session.request == OPEN;
        progress = new AlertDialog.Builder(this)
            .setMessage(opening ? "Opening drawing…" : "Saving and checking copy…")
            .setCancelable(false)
            .show();
        session.transfer.whenComplete((bytes, error) -> runOnUiThread(() -> {
            if (isDestroyed() || isFinishing()) return;
            progress.dismiss();
            progress = null;
            session.transfer = null;
            session.request = 0;
            if (error != null) {
                Throwable cause = error instanceof CompletionException ? error.getCause() : error;
                showError(cause.toString());
                return;
            }
            if (opening) {
                if (surface.hasInput() || session.revision != engine.revision()) {
                    showError("The current drawing changed. Please open the file again.");
                    return;
                }
                try {
                    engine.decode(bytes);
                    session.source = session.target;
                    session.imported = true;
                    update(false);
                } catch (IOException invalid) {
                    showError(invalid.getMessage());
                }
            } else {
                Toast.makeText(this, "Copy saved and verified", Toast.LENGTH_SHORT).show();
            }
        }));
    }

    private void showError(String message) {
        new AlertDialog.Builder(this).setTitle("File operation failed")
            .setMessage(message).setPositiveButton("OK", null).show();
    }

    private void leave() {
        if (!surface.finishInput()) return;
        if (!engine.modified) {
            finish();
            return;
        }
        AlertDialog.Builder prompt = new AlertDialog.Builder(this)
            .setMessage("Leave with unsaved edits?")
            .setNegativeButton("Cancel", null)
            .setNeutralButton("Discard", (dialog, which) -> finish());
        if (!engine.loadFailed) {
            prompt.setPositiveButton("Save", (dialog, which) -> save(true));
        }
        prompt.show();
    }

    @Override public boolean dispatchKeyEvent(KeyEvent event) {
        if (Build.VERSION.SDK_INT < 33 && event.getKeyCode() == KeyEvent.KEYCODE_BACK) {
            if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) leave();
            return true;
        }
        if (event.isCtrlPressed() && !event.isAltPressed() && !event.isMetaPressed()) {
            int key = event.getKeyCode();
            if (key == KeyEvent.KEYCODE_Z || key == KeyEvent.KEYCODE_Y
                    || key == KeyEvent.KEYCODE_S || key == KeyEvent.KEYCODE_O) {
                if (event.getAction() == KeyEvent.ACTION_DOWN && event.getRepeatCount() == 0) {
                    if (key == KeyEvent.KEYCODE_O) pick(OPEN);
                    else if (key == KeyEvent.KEYCODE_S && event.isShiftPressed()) pick(COPY);
                    else if (key == KeyEvent.KEYCODE_S) save(false);
                    else history(key == KeyEvent.KEYCODE_Y || event.isShiftPressed());
                }
                return true;
            }
        }
        return super.dispatchKeyEvent(event);
    }

    @Override protected void onPause() {
        surface.cancelInput();
        super.onPause();
    }

    @Override public Object onRetainNonConfigurationInstance() {
        return session;
    }

    @Override protected void onDestroy() {
        if (progress != null) progress.dismiss();
        if (!isChangingConfigurations()) engine.close();
        super.onDestroy();
    }
}
