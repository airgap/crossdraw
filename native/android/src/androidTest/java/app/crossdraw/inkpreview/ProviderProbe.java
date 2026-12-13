package app.crossdraw.inkpreview;

import android.content.ContentProvider;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.content.pm.ProviderInfo;
import android.database.Cursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.nio.file.Files;
import java.util.Arrays;

// In-process provider backed only by a fresh file in the test run's cache.
final class ProviderProbe extends ContentProvider {
    private final File file;

    private ProviderProbe(File file) {
        this.file = file;
    }

    @Override public boolean onCreate() { return true; }
    @Override public String getType(Uri uri) { return "application/octet-stream"; }
    @Override public Cursor query(Uri uri, String[] p, String s, String[] a, String o) {
        throw new UnsupportedOperationException();
    }
    @Override public Uri insert(Uri uri, ContentValues values) { throw new UnsupportedOperationException(); }
    @Override public int update(Uri uri, ContentValues values, String where, String[] args) {
        throw new UnsupportedOperationException();
    }
    @Override public int delete(Uri uri, String where, String[] args) {
        throw new UnsupportedOperationException();
    }

    @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.parseMode(mode));
    }

    static void run(Context context) throws IOException {
        File target = File.createTempFile("probe", ".crow", context.getCacheDir());
        try (InkEngine original = new InkEngine(); InkEngine reopened = new InkEngine()) {
            ProviderProbe provider = new ProviderProbe(target);
            ProviderInfo info = new ProviderInfo();
            info.authority = "app.crossdraw.inkpreview.probe";
            provider.attachInfo(context, info);
            ContentResolver resolver = ContentResolver.wrap(provider);
            Uri uri = Uri.parse("content://" + info.authority + "/copy");
            original.begin(10, 10, .25f);
            original.push(150, 75, .95f);
            if (!original.end()) throw new AssertionError("Invalid stroke");
            byte[] project = original.encode();
            ProjectFiles.saveCopy(resolver, null, uri, project);
            byte[] saved = ProjectFiles.open(resolver, uri);
            if (!Arrays.equals(project, saved)) throw new AssertionError("Provider changed data");
            reopened.decode(saved);
            if (!reopened.canUndo()) throw new AssertionError("Reopened project is not editable");
            for (Uri destination : new Uri[]{uri, uri.buildUpon().appendPath("alias").build()}) {
                try {
                    ProjectFiles.saveCopy(resolver, uri, destination, new byte[]{5});
                    throw new AssertionError("Overwrite permitted");
                } catch (IOException rejected) {
                    if (!Arrays.equals(project, Files.readAllBytes(target.toPath()))) {
                        throw new AssertionError("Source changed after rejection", rejected);
                    }
                }
            }
            try {
                ProjectFiles.verify(new ByteArrayInputStream(Arrays.copyOf(saved, saved.length - 1)), project);
                throw new AssertionError("Accepted truncated copy");
            } catch (IOException rejected) {
                if (!rejected.getMessage().contains("incomplete")) throw rejected;
            }
        } finally {
            Files.delete(target.toPath());
        }
    }
}
