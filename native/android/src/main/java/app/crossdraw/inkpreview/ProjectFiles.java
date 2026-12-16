package app.crossdraw.inkpreview;

import android.content.ContentResolver;
import android.content.res.AssetFileDescriptor;
import android.database.Cursor;
import android.net.Uri;
import android.provider.OpenableColumns;
import android.os.CancellationSignal;
import android.os.ParcelFileDescriptor;
import java.io.ByteArrayOutputStream;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.channels.FileLock;
import java.nio.channels.OverlappingFileLockException;

final class ProjectFiles {
    static final class Problem extends IOException {
        final int reason;

        Problem(int reason) {
            this.reason = reason;
        }

        Problem(int reason, Throwable cause) {
            super(cause);
            this.reason = reason;
        }
    }

    private static final int MAX_BYTES = 16 * 1024 * 1024;

    static byte[] read(InputStream input) throws IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        byte[] block = new byte[32768];
        int n;
        while ((n = input.read(block, 0, Math.min(block.length, MAX_BYTES + 1 - bytes.size()))) != -1) {
            if (bytes.size() + n > MAX_BYTES) throw new Problem(R.string.too_large);
            bytes.write(block, 0, n);
        }
        return bytes.toByteArray();
    }

    private static InputStream stream(ContentResolver resolver, Uri document) throws IOException {
        if (!ContentResolver.SCHEME_CONTENT.equals(document.getScheme())) {
            throw new Problem(R.string.choose_provider);
        }
        try {
            InputStream input = resolver.openInputStream(document);
            if (input == null) throw new Problem(R.string.provider_open);
            return input;
        } catch (SecurityException denied) {
            throw new Problem(R.string.provider_denied, denied);
        }
    }

    static byte[] openSelection(ContentResolver resolver, Uri source, String expected,
                                CancellationSignal signal) throws IOException {
        if (!ContentResolver.SCHEME_CONTENT.equals(source.getScheme())) throw new Problem(R.string.choose_provider);
        // Only the current picker result grants access. Never resolve project metadata as a path.
        if (expected != null) {
            String name = OpenableColumns.DISPLAY_NAME;
            try (Cursor rows = resolver.query(source, new String[]{name}, null, null, null, signal)) {
                if (rows == null || !rows.moveToFirst() || rows.getColumnIndex(name) < 0
                    || !expected.equals(rows.getString(rows.getColumnIndexOrThrow(name))) || rows.moveToNext())
                    throw new Problem(R.string.wrong_link_name);
            } catch (SecurityException denied) {
                throw new Problem(R.string.provider_denied, denied);
            } catch (UnsupportedOperationException | IllegalArgumentException unsupported) {
                throw new Problem(R.string.wrong_link_name, unsupported);
            }
        }
        signal.throwIfCanceled();
        try (AssetFileDescriptor file = resolver.openAssetFileDescriptor(source, "r", signal)) {
            if (file == null) throw new Problem(R.string.provider_open);
            try (InputStream input = file.createInputStream()) {
                return read(input);
            }
        } catch (SecurityException denied) {
            throw new Problem(R.string.provider_denied, denied);
        }
    }

    static byte[] open(ContentResolver resolver, Uri source) throws IOException {
        try (InputStream input = stream(resolver, source)) {
            return read(input);
        }
    }

    static void saveCopy(ContentResolver resolver, Uri source, Uri target, byte[] data) throws IOException {
        if (target.equals(source)) throw new Problem(R.string.choose_original);
        // Providers can expose one file under multiple URIs. Never truncate existing artwork.
        try (InputStream input = stream(resolver, target)) {
            if (input.read() != -1) throw new Problem(R.string.already_exists);
        }
        // Reopening with "wt" would truncate a different document if the provider redirected the URI.
        ParcelFileDescriptor handle;
        try {
            handle = resolver.openFileDescriptor(target, "rw");
        } catch (SecurityException denied) {
            throw new Problem(R.string.provider_denied, denied);
        } catch (FileNotFoundException | UnsupportedOperationException | IllegalArgumentException unsupported) {
            throw new Problem(R.string.provider_create, unsupported);
        }
        if (handle == null) throw new Problem(R.string.provider_create);
        try (handle) {
            try (FileOutputStream output = new FileOutputStream(handle.getFileDescriptor())) {
                if (handle.getStatSize() < 0) throw new Problem(R.string.provider_create);
                writeEmpty(output.getChannel(), data);
            } catch (IOException failure) {
                handle.closeWithError("Copy failed");
                throw failure;
            }
        }
        // A successful close does not guarantee a complete write through a provider.
        try (InputStream input = stream(resolver, target)) {
            verify(input, data);
        }
    }

    static void writeEmpty(FileChannel channel, byte[] data) throws IOException {
        // Advisory locking excludes cooperating writers. The descriptor check still protects redirected copies.
        FileLock lock;
        try {
            lock = channel.tryLock();
        } catch (IOException | OverlappingFileLockException | UnsupportedOperationException unavailable) {
            throw new Problem(R.string.provider_create, unavailable);
        }
        if (lock == null) throw new Problem(R.string.provider_create);
        try (lock) {
            if (channel.size() != 0) throw new Problem(R.string.already_exists);
            if (channel.position() != 0) throw new Problem(R.string.provider_create);
            ByteBuffer bytes = ByteBuffer.wrap(data);
            while (bytes.hasRemaining()) {
                if (channel.write(bytes) == 0) throw new Problem(R.string.incomplete);
            }
            channel.force(true);
        }
    }

    static void verify(InputStream input, byte[] expected) throws IOException {
        byte[] block = new byte[32768];
        int offset = 0;
        int n;
        while ((n = input.read(block)) != -1) {
            for (int i = 0; i < n; i++) {
                if (offset == expected.length || expected[offset++] != block[i]) {
                    throw new Problem(R.string.changed_copy);
                }
            }
        }
        if (offset != expected.length) throw new Problem(R.string.incomplete);
    }
}
