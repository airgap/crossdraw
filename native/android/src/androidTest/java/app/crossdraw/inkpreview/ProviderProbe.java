package app.crossdraw.inkpreview;

import android.content.ContentProvider;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.content.pm.ProviderInfo;
import android.database.Cursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.util.Xml;
import org.xmlpull.v1.XmlPullParser;
import org.xmlpull.v1.XmlPullParserException;
import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.nio.ByteBuffer;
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

    private static void export(ContentResolver resolver, File target, InkEngine editor, int type)
            throws IOException, XmlPullParserException {
        boolean png = type == MainActivity.PNG;
        Intent intent = MainActivity.documentIntent(type);
        if (!Intent.ACTION_CREATE_DOCUMENT.equals(intent.getAction())
            || !intent.hasCategory(Intent.CATEGORY_OPENABLE)
            || !(png ? "image/png" : "image/svg+xml").equals(intent.getType())
            || !(png ? "Drawing.png" : "Drawing.svg").equals(intent.getStringExtra(Intent.EXTRA_TITLE))) {
            throw new AssertionError("Wrong export picker");
        }

        byte[] output = png ? editor.png() : editor.svg();
        Uri destination = Uri.parse("content://app.crossdraw.inkpreview.probe/export");
        Files.write(target.toPath(), new byte[0]);
        ProjectFiles.saveCopy(resolver, null, destination, output);
        byte[] data = Files.readAllBytes(target.toPath());
        if (!Arrays.equals(data, output)) throw new AssertionError("Export bytes changed");
        if (png) {
            Bitmap decoded = BitmapFactory.decodeByteArray(data, 0, data.length);
            if (decoded.getWidth() != InkEngine.WIDTH || decoded.getHeight() != InkEngine.HEIGHT
                || decoded.getPixel(35, 210) != 0xffc54437 || decoded.getPixel(990, 760) != 0xffffffff) {
                throw new AssertionError("Wrong PNG color or dimensions");
            }
            ByteBuffer pixels = ByteBuffer.allocateDirect(decoded.getByteCount());
            ByteBuffer expected = ByteBuffer.allocateDirect(decoded.getByteCount());
            decoded.copyPixelsToBuffer(pixels);
            pixels.rewind();
            editor.render(expected);
            if (!pixels.equals(expected)) throw new AssertionError("PNG changed drawing pixels");
        } else {
            XmlPullParser xml = Xml.newPullParser();
            xml.setInput(new ByteArrayInputStream(data), "UTF-8");
            boolean page = false, ink = false;
            for (int event = xml.next(); event != XmlPullParser.END_DOCUMENT; event = xml.next()) {
                if (event != XmlPullParser.START_TAG) continue;
                if ("svg".equals(xml.getName())) page = "0 0 1024 768".equals(xml.getAttributeValue(null, "viewBox"));
                if ("path".equals(xml.getName()) && "#c54437".equalsIgnoreCase(xml.getAttributeValue(null, "fill"))) {
                    String geometry = xml.getAttributeValue(null, "d");
                    ink = geometry.startsWith("M") && geometry.contains("Z");
                }
            }
            if (!page || !ink) throw new AssertionError("SVG artboard or colored outline missing");
        }
    }

    static void run(Context context) throws IOException, XmlPullParserException {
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
            original.setBrush(0xC54437, 20);
            original.begin(35, 210, 1);
            original.push(90, 210, 1);
            if (!original.end()) throw new AssertionError("Colored brush rejected");
            export(resolver, target, original, MainActivity.PNG);
            export(resolver, target, original, MainActivity.SVG);
        } finally {
            Files.delete(target.toPath());
        }
    }
}
