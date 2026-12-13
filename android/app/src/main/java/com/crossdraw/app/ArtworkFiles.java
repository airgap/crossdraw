package com.crossdraw.app;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.util.Base64;
import androidx.activity.result.ActivityResult;
import com.getcapacitor.JSObject;
import com.getcapacitor.Plugin;
import com.getcapacitor.PluginCall;
import com.getcapacitor.PluginMethod;
import com.getcapacitor.annotation.ActivityCallback;
import com.getcapacitor.annotation.CapacitorPlugin;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;

@CapacitorPlugin(name = "ArtworkFiles")
public class ArtworkFiles extends Plugin {
    private boolean choosing;
    private Uri destination;
    private OutputStream stream;

    @PluginMethod
    public void create(PluginCall call) {
        if (choosing || destination != null) {
            call.reject("A save is already in progress.");
            return;
        }
        // CREATE_DOCUMENT allocates a new name on collisions, protecting the source.
        Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType("application/octet-stream")
            .putExtra(Intent.EXTRA_TITLE, call.getString("name"));
        choosing = true;
        try {
            startActivityForResult(call, intent, "chosen");
        } catch (RuntimeException e) {
            choosing = false;
            call.reject("Cannot open the document picker.", e);
        }
    }

    @ActivityCallback
    private void chosen(PluginCall call, ActivityResult result) {
        execute(() -> {
            choosing = false;
            if (call == null) return;
            if (result.getResultCode() == Activity.RESULT_CANCELED) {
                call.resolve(new JSObject().put("cancelled", true));
                return;
            }
            if (result.getResultCode() != Activity.RESULT_OK || result.getData() == null ||
                    result.getData().getData() == null) {
                call.reject("No document was granted.");
                return;
            }
            destination = result.getData().getData();
            try {
                stream = getContext().getContentResolver().openOutputStream(destination, "wt");
                if (stream == null) throw new IOException("Document provider unavailable.");
                call.resolve(new JSObject().put("cancelled", false));
            } catch (IOException | SecurityException | IllegalArgumentException e) {
                destination = null;
                call.reject("Cannot write the new document.", e);
            }
        });
    }

    @PluginMethod
    public void append(PluginCall call) {
        if (stream == null) {
            call.reject("No open destination.");
            return;
        }
        try {
            stream.write(Base64.decode(call.getString("data"), Base64.NO_WRAP));
            call.resolve();
        } catch (IOException | IllegalArgumentException | SecurityException e) {
            call.reject("Cannot write the copy. Check available space and access.", e);
        }
    }

    @PluginMethod
    public void finish(PluginCall call) {
        if (stream == null) {
            call.reject("No open destination.");
            return;
        }
        try {
            stream.close();
            stream = null;
            MessageDigest digest = MessageDigest.getInstance("SHA-256");
            try (InputStream input = getContext().getContentResolver().openInputStream(destination)) {
                if (input == null) throw new IOException("Cannot reopen the new document.");
                byte[] block = new byte[65536];
                int count;
                while ((count = input.read(block)) != -1) digest.update(block, 0, count);
            }
            StringBuilder hash = new StringBuilder();
            for (byte value : digest.digest()) hash.append(String.format("%02x", value & 255));
            if (!hash.toString().equals(call.getString("sha256"))) {
                call.reject("The saved copy differs from the drawing.");
                return;
            }
            destination = null;
            call.resolve();
        } catch (IOException | SecurityException | IllegalArgumentException | NoSuchAlgorithmException e) {
            call.reject("Cannot verify the saved copy.", e);
        }
    }

    @Override
    protected void handleOnDestroy() {
        try {
            if (stream != null) stream.close();
        } catch (IOException e) {
            android.util.Log.e("ArtworkFiles", "Could not close the incomplete document.", e);
        } finally {
            stream = null;
            destination = null;
        }
        super.handleOnDestroy();
    }

    @PluginMethod
    public void abort(PluginCall call) {
        try {
            if (stream != null) stream.close();
            call.resolve();
        } catch (IOException e) {
            call.reject("Could not close the incomplete copy.", e);
        } finally {
            stream = null;
            destination = null;
        }
    }
}
