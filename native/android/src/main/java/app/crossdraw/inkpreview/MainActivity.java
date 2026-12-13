package app.crossdraw.inkpreview;

import android.app.Activity;
import android.app.AlertDialog;
import android.os.Build;
import android.os.Bundle;
import android.window.OnBackInvokedDispatcher;
import android.view.KeyEvent;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.Toast;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;

public final class MainActivity extends Activity {
    private InkEngine engine;
    private InkView surface;
    private Button undo, redo, save, reopen;
    private File preview;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        preview = new File(getFilesDir(), "preview.crow");
        engine = (InkEngine) getLastNonConfigurationInstance();
        boolean fresh = engine == null;
        if (fresh) engine = new InkEngine();

        LinearLayout page = new LinearLayout(this);
        page.setOrientation(LinearLayout.VERTICAL);
        page.setBackgroundColor(0xff202632);
        page.setFitsSystemWindows(true);
        LinearLayout toolbar = new LinearLayout(this);
        page.addView(toolbar, ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        undo = button(toolbar, "Undo", () -> history(false));
        redo = button(toolbar, "Redo", () -> history(true));
        save = button(toolbar, "Save", this::save);
        reopen = button(toolbar, "Reopen", this::reopen);
        surface = new InkView(this, engine, () -> update(true));
        page.addView(surface, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        setContentView(page);
        update(engine.modified);
        if (fresh && preview.exists()) load();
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

    private void save() {
        if (!surface.finishInput() || !save.isEnabled()) return;
        File pending = new File(getFilesDir(), "preview.crow.tmp");
        try {
            byte[] data = engine.encode();
            try (FileOutputStream out = new FileOutputStream(pending)) {
                out.write(data);
                out.getFD().sync();
            }
            Files.move(pending.toPath(), preview.toPath(), StandardCopyOption.ATOMIC_MOVE);
            update(false);
            Toast.makeText(this, "Saved in Ink Preview", Toast.LENGTH_SHORT).show();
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
        try {
            engine.decode(Files.readAllBytes(preview.toPath()));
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
            prompt.setPositiveButton("Save", (dialog, which) -> {
                save();
                if (!engine.modified) finish();
            });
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
            if (key == KeyEvent.KEYCODE_Z || key == KeyEvent.KEYCODE_Y || key == KeyEvent.KEYCODE_S) {
                if (event.getAction() == KeyEvent.ACTION_DOWN && event.getRepeatCount() == 0) {
                    if (key == KeyEvent.KEYCODE_S) save();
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
        return engine;
    }

    @Override protected void onDestroy() {
        if (!isChangingConfigurations()) engine.close();
        super.onDestroy();
    }
}
