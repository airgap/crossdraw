package com.crossdraw.app;

import android.app.Activity;
import android.content.ContentResolver;
import android.content.Intent;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.util.Base64;
import androidx.activity.result.ActivityResult;
import com.getcapacitor.JSObject;
import com.getcapacitor.Plugin;
import com.getcapacitor.PluginCall;
import com.getcapacitor.PluginMethod;
import com.getcapacitor.annotation.ActivityCallback;
import com.getcapacitor.annotation.CapacitorPlugin;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.channels.FileChannel;
import java.nio.channels.FileLock;
import java.nio.channels.OverlappingFileLockException;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;

@CapacitorPlugin(name = "ArtworkFiles")
public class ArtworkFiles extends Plugin {
    private boolean choosing;
    private Uri destination;
    private ParcelFileDescriptor descriptor;
    private FileOutputStream stream;
    private FileLock lock;

    @PluginMethod
    public void create(PluginCall call) {
        if (choosing || destination != null) {
            call.reject("A save is already in progress.");
            return;
        }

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
            // A restored picker result has no surviving WebView callback to write or close the file.
            if (call == null || PluginCall.CALLBACK_ID_DANGLING.equals(call.getCallbackId())) return;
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
                ContentResolver resolver = getContext().getContentResolver();
                if (!ContentResolver.SCHEME_CONTENT.equals(destination.getScheme())) {
                    throw new IOException("Choose a document provider.");
                }
                try (InputStream prior = resolver.openInputStream(destination)) {
                    if (prior == null || prior.read() != -1) throw new IOException("Choose an empty file.");
                }
                // The provider may resolve the URI to another file after the first read.
                descriptor = resolver.openFileDescriptor(destination, "rw");
                if (descriptor == null || descriptor.getStatSize() < 0) {
                    throw new IOException("Choose a seekable destination.");
                }
                stream = new FileOutputStream(descriptor.getFileDescriptor());
                lock = reserve(stream.getChannel());
                call.resolve(new JSObject().put("cancelled", false));
            } catch (IOException | SecurityException | IllegalArgumentException | UnsupportedOperationException e) {
                try {
                    closeCopy(false);
                } catch (IOException closeFailure) {
                    e.addSuppressed(closeFailure);
                }
                destination = null;
                call.reject("Choose a new, empty file in Downloads or a folder allowing read, write and locking.", e);
            }
        });
    }

    static FileLock reserve(FileChannel channel) throws IOException {
        FileLock held;
        try {
            held = channel.tryLock();
        } catch (OverlappingFileLockException busy) {
            throw new IOException("Destination already in use.", busy);
        }
        if (held == null) throw new IOException("Destination already in use.");
        if (channel.size() != 0 || channel.position() != 0) {
            held.release();
            throw new IOException("Choose a new, empty file.");
        }
        return held;
    }

    private void closeCopy(boolean complete) throws IOException {
        if (descriptor == null) return;
        try (ParcelFileDescriptor file = descriptor) {
            try (FileOutputStream output = stream; FileLock held = lock) {
                if (complete) output.getChannel().force(true);
            } catch (IOException failure) {
                file.closeWithError("Cannot write the copy.");
                throw failure;
            }
            if (!complete) file.closeWithError("Copy cancelled.");
        } finally {
            descriptor = null;
            stream = null;
            lock = null;
        }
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
            call.reject("The new copy may be incomplete. Check available space and access.", e);
        }
    }

    @PluginMethod
    public void finish(PluginCall call) {
        if (stream == null) {
            call.reject("No open destination.");
            return;
        }
        try {
            closeCopy(true);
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
            call.reject("Cannot verify the saved copy. Keep the original.", e);
        }
    }

    @Override
    protected void handleOnDestroy() {
        // Capacitor drains the worker queue after this callback. Closing here could race a pending write.
        execute(() -> {
            try {
                closeCopy(false);
            } catch (IOException e) {
                android.util.Log.e("ArtworkFiles", "Could not close the incomplete document.", e);
            } finally {
                destination = null;
            }
        });
        super.handleOnDestroy();
    }

    @PluginMethod
    public void abort(PluginCall call) {
        try {
            closeCopy(false);
            call.resolve();
        } catch (IOException e) {
            call.reject("Could not close the incomplete copy.", e);
        } finally {
            destination = null;
        }
    }
}
