package app.crossdraw.inkpreview;

import android.content.ContentResolver;
import android.net.Uri;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;

final class ProjectFiles {
    private static final int MAX_BYTES = 16 * 1024 * 1024;

    static byte[] read(InputStream input) throws IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        byte[] block = new byte[32768];
        int n;
        while ((n = input.read(block, 0, Math.min(block.length, MAX_BYTES + 1 - bytes.size()))) != -1) {
            if (bytes.size() + n > MAX_BYTES) throw new IOException("Preview files must be 16 MiB or smaller.");
            bytes.write(block, 0, n);
        }
        return bytes.toByteArray();
    }

    private static InputStream stream(ContentResolver resolver, Uri document) throws IOException {
        if (!ContentResolver.SCHEME_CONTENT.equals(document.getScheme())) {
            throw new IOException("Choose a file from a document provider.");
        }
        InputStream input = resolver.openInputStream(document);
        if (input == null) throw new IOException("The provider could not open this file.");
        return input;
    }

    static byte[] open(ContentResolver resolver, Uri source) throws IOException {
        try (InputStream input = stream(resolver, source)) {
            return read(input);
        }
    }

    static void saveCopy(ContentResolver resolver, Uri source, Uri target, byte[] data) throws IOException {
        if (target.equals(source)) throw new IOException("Choose a new file, separate from the original.");
        // Providers can expose one file under multiple URIs. Never truncate existing artwork.
        try (InputStream input = stream(resolver, target)) {
            if (input.read() != -1) throw new IOException("This file already has content. Choose a new file.");
        }
        try (OutputStream output = resolver.openOutputStream(target, "wt")) {
            if (output == null) throw new IOException("The provider could not create the copy.");
            output.write(data);
        }
        // A successful close does not guarantee a complete write through a provider.
        try (InputStream input = stream(resolver, target)) {
            verify(input, data);
        }
    }

    static void verify(InputStream input, byte[] expected) throws IOException {
        byte[] block = new byte[32768];
        int offset = 0;
        int n;
        while ((n = input.read(block)) != -1) {
            for (int i = 0; i < n; i++) {
                if (offset == expected.length || expected[offset++] != block[i]) {
                    throw new IOException("The saved copy differs from the drawing.");
                }
            }
        }
        if (offset != expected.length) throw new IOException("The saved copy is incomplete.");
    }
}
