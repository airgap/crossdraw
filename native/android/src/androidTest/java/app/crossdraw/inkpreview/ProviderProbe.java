package app.crossdraw.inkpreview;

import android.content.ContentProvider;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.pdf.PdfRenderer;
import android.content.pm.ProviderInfo;
import android.database.Cursor;
import android.net.Uri;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.ParcelFileDescriptor;
import android.os.ProxyFileDescriptorCallback;
import android.os.storage.StorageManager;
import android.system.ErrnoException;
import android.system.OsConstants;
import android.util.Xml;
import org.xmlpull.v1.XmlPullParser;
import org.xmlpull.v1.XmlPullParserException;
import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.nio.channels.FileLock;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.util.Arrays;

// In-process provider backed only by a fresh file in the test run's cache.
final class ProviderProbe extends ContentProvider {
    private enum Fault { NONE, REDIRECT, DENIED, EXPIRED, REVOKED, STREAM, UNSUPPORTED, CORRUPT, LOCKED, QUOTA, VERIFY_QUOTA }
    private Fault fault = Fault.NONE;
    private File original;
    private boolean writeRequested;
    private volatile boolean quotaReached;
    private Handler handler;
    private final File file;
    Runnable beforeQuery;

    ProviderProbe(File file) {
        this.file = file;
    }

    @Override public boolean onCreate() { return true; }
    @Override public String getType(Uri uri) { return "application/octet-stream"; }
    @Override public Cursor query(Uri uri, String[] p, String s, String[] a, String o) {
        if (!Arrays.equals(p, new String[]{android.provider.OpenableColumns.DISPLAY_NAME}))
            throw new UnsupportedOperationException();
        if (beforeQuery != null) beforeQuery.run();
        android.database.MatrixCursor rows = new android.database.MatrixCursor(p);
        rows.addRow(new Object[]{file.getName()});
        return rows;
    }
    @Override public Uri insert(Uri uri, ContentValues values) { throw new UnsupportedOperationException(); }
    @Override public int update(Uri uri, ContentValues values, String where, String[] args) {
        throw new UnsupportedOperationException();
    }
    @Override public int delete(Uri uri, String where, String[] args) {
        throw new UnsupportedOperationException();
    }

    @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        boolean write = mode.contains("w");
        if (fault == Fault.DENIED || (fault == Fault.EXPIRED && write)
            || (fault == Fault.REVOKED && writeRequested && !write)) throw new SecurityException("Grant expired");
        if (write && fault == Fault.UNSUPPORTED) throw new FileNotFoundException("No random access");
        if (write) writeRequested = true;
        boolean verifyQuota = fault == Fault.VERIFY_QUOTA && writeRequested && !write;
        if (verifyQuota || (write && (fault == Fault.STREAM || fault == Fault.QUOTA))) {
            try {
                if (fault == Fault.STREAM) {
                    ParcelFileDescriptor[] pipe = ParcelFileDescriptor.createPipe();
                    pipe[0].close();
                    return pipe[1];
                }
                StorageManager storage = getContext().getSystemService(StorageManager.class);
                ParcelFileDescriptor proxy = storage.openProxyFileDescriptor(ParcelFileDescriptor.MODE_READ_WRITE,
                    new ProxyFileDescriptorCallback() {
                        @Override public long onGetSize() { return verifyQuota ? file.length() : 0; }
                        @Override public int onRead(long offset, int size, byte[] data) throws ErrnoException {
                            quotaReached = true;
                            throw new ErrnoException("readback", OsConstants.ENOSPC);
                        }
                        @Override public int onWrite(long offset, int size, byte[] data) throws ErrnoException {
                            quotaReached = true;
                            throw new ErrnoException("quota", OsConstants.ENOSPC);
                        }
                        @Override public void onRelease() {}
                    }, handler);
                if (verifyQuota) return proxy;
                // AppFuse rejects locks before client writes. Exercise ENOSPC during provider allocation instead.
                try (FileOutputStream staging = new ParcelFileDescriptor.AutoCloseOutputStream(proxy)) {
                    staging.write(0);
                    throw new AssertionError("Provider allocated storage despite quota");
                } catch (IOException quota) {
                    FileNotFoundException refused = new FileNotFoundException("Cannot allocate destination");
                    refused.initCause(quota);
                    throw refused;
                }
            } catch (FileNotFoundException refused) {
                throw refused;
            } catch (IOException failed) {
                throw new AssertionError("Cannot create test descriptor", failed);
            }
        }
        boolean redirected = write && fault == Fault.REDIRECT;
        boolean changed = !write && writeRequested && fault == Fault.CORRUPT;
        return ParcelFileDescriptor.open(redirected || changed ? original : file, ParcelFileDescriptor.parseMode(mode));
    }

    private static void failures(Context context) throws IOException {
        File original = File.createTempFile("original", ".crow", context.getCacheDir());
        File target = File.createTempFile("copy", ".crow", context.getCacheDir());
        HandlerThread io = new HandlerThread("quota-provider");
        io.start();
        try (InkEngine editor = new InkEngine(); InkEngine reopened = new InkEngine()) {
            editor.begin(110, 112, .4f, 0);
            editor.push(126, 160, .91f);
            if (!editor.end()) throw new AssertionError("Cannot create source");
            byte[] prior = editor.encode();
            Files.write(original.toPath(), prior);
            editor.begin(345, 111, .65f, 0);
            editor.push(400, 100, .4f);
            if (!editor.end()) throw new AssertionError("Cannot modify source");
            byte[] data = editor.encode();
            ProviderProbe provider = new ProviderProbe(target);
            provider.original = original;
            provider.handler = new Handler(io.getLooper());
            ProviderInfo info = new ProviderInfo();
            info.authority = "app.crossdraw.inkpreview.faults";
            provider.attachInfo(context, info);
            ContentResolver resolver = ContentResolver.wrap(provider);
            Uri source = Uri.parse("content://" + info.authority + "/source");
            Uri destination = Uri.parse("content://" + info.authority + "/new");
            for (Fault fault : Fault.values()) {
                Files.write(target.toPath(), new byte[0]);
                provider.fault = fault;
                provider.writeRequested = false;
                provider.quotaReached = false;
                try (FileOutputStream competitor = fault == Fault.LOCKED ? new FileOutputStream(target) : null;
                     FileLock held = competitor == null ? null : competitor.getChannel().lock()) {
                    ProjectFiles.saveCopy(resolver, source, destination, data);
                    if (fault != Fault.NONE) throw new AssertionError("Reported success for " + fault);
                    reopened.decode(ProjectFiles.open(resolver, destination));
                    if (!Arrays.equals(reopened.png(), editor.png())) throw new AssertionError("Reopen mismatch");
                } catch (IOException failure) {
                    if (fault == Fault.NONE) throw failure;
                    if (fault == Fault.QUOTA || fault == Fault.VERIFY_QUOTA) {
                        Throwable root = failure;
                        while (root.getCause() != null) root = root.getCause();
                        boolean noSpace = root instanceof ErrnoException errno && errno.errno == OsConstants.ENOSPC;
                        if (!provider.quotaReached || (!noSpace && !root.toString().contains("ENOSPC")
                                && !root.toString().contains(android.system.Os.strerror(OsConstants.ENOSPC)))) {
                            throw new AssertionError("Expected provider ENOSPC", failure);
                        }
                    } else {
                        int reason = switch (fault) {
                            case REDIRECT -> R.string.already_exists;
                            case DENIED, EXPIRED, REVOKED -> R.string.provider_denied;
                            case STREAM, UNSUPPORTED, LOCKED -> R.string.provider_create;
                            case CORRUPT -> R.string.changed_copy;
                            default -> throw new AssertionError(fault);
                        };
                        if (!(failure instanceof ProjectFiles.Problem problem) || problem.reason != reason) {
                            throw new AssertionError("Incorrect error for " + fault, failure);
                        }
                    }
                } finally {
                    if (!Arrays.equals(prior, Files.readAllBytes(original.toPath()))) {
                        throw new AssertionError("Overwrote original through " + fault);
                    }
                }
                if (fault == Fault.NONE || fault == Fault.REVOKED || fault == Fault.CORRUPT || fault == Fault.VERIFY_QUOTA) {
                    if (!Arrays.equals(data, Files.readAllBytes(target.toPath()))) {
                        throw new AssertionError("Unexpected copy bytes for " + fault);
                    }
                } else if (target.length() != 0) throw new AssertionError("Changed target for " + fault);
            }
        } finally {
            io.quitSafely();
            Files.delete(target.toPath());
            Files.delete(original.toPath());
        }
    }

    private static void export(Context context, ContentResolver resolver, File target, InkEngine editor, int type)
            throws IOException, XmlPullParserException {
        boolean png = type == MainActivity.PNG;
        Intent intent = MainActivity.documentIntent(context, type);
        if (!Intent.ACTION_CREATE_DOCUMENT.equals(intent.getAction())
            || !intent.hasCategory(Intent.CATEGORY_OPENABLE)
            || !(png ? "image/png" : "image/svg+xml").equals(intent.getType())
            || !context.getString(R.string.export_file, png ? "png" : "svg").equals(intent.getStringExtra(Intent.EXTRA_TITLE))) {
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

    private static void checkApng(byte[] data) {
        byte[] signature = {(byte) 0x89, 'P', 'N', 'G', '\r', '\n', 0x1a, '\n'};
        if (data.length < 8 || !Arrays.equals(Arrays.copyOf(data, 8), signature)) {
            throw new AssertionError("APNG signature");
        }
        ByteBuffer chunks = ByteBuffer.wrap(data, 8, data.length - 8);
        int animations = 0, controls = 0, frames = -1;
        boolean image = false, end = false;
        while (!end && chunks.remaining() >= 12) {
            int length = chunks.getInt(), type = chunks.getInt();
            if (length < 0 || length > chunks.remaining() - 4) throw new AssertionError("APNG chunk length");
            if (type == 0x6163544c) {
                animations++;
                if (image || length != 8) throw new AssertionError("APNG acTL placement");
                frames = chunks.getInt(chunks.position());
            } else if (type == 0x6663544c) {
                int start = chunks.position();
                if (length != 26 || Short.toUnsignedInt(chunks.getShort(start + 20)) != (controls == 0 ? 120 : 240)
                    || Short.toUnsignedInt(chunks.getShort(start + 22)) != 1000) {
                    throw new AssertionError("APNG frame delay");
                }
                controls++;
            } else if (type == 0x49444154) {
                if (controls != 1) throw new AssertionError("APNG default image is not its first frame");
                image = true;
            }
            end = type == 0x49454e44;
            chunks.position(chunks.position() + length + 4);
        }
        if (!end || chunks.hasRemaining() || !image || animations != 1 || controls != 2 || frames != 2) {
            throw new AssertionError("APNG chunks acTL " + animations + " fcTL " + controls + " frames " + frames);
        }
        Bitmap still = BitmapFactory.decodeByteArray(data, 0, data.length);
        if (still == null || still.getWidth() != 64 || still.getHeight() != 48 || still.getPixel(10, 10) != 0xffc54437) {
            throw new AssertionError("APNG default image");
        }
    }

    private static void checkPages(File target) throws IOException {
        try (PdfRenderer pdf = new PdfRenderer(ParcelFileDescriptor.open(target, ParcelFileDescriptor.MODE_READ_ONLY))) {
            if (pdf.getPageCount() != 2) throw new AssertionError("Timeline PDF page count");
            for (int i = 0; i < pdf.getPageCount(); i++) {
                try (PdfRenderer.Page page = pdf.openPage(i)) {
                    if (page.getWidth() != 64 || page.getHeight() != 48) throw new AssertionError("Timeline PDF size");
                    Bitmap paper = Bitmap.createBitmap(64, 48, Bitmap.Config.ARGB_8888);
                    page.render(paper, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY);
                    int color = i == 0 ? 0xffc54437 : 0xffffffff;
                    if (paper.getPixel(10, 10) != color || paper.getPixel(63, 47) != 0xffffffff) {
                        throw new AssertionError("Timeline PDF frame visibility or color on page " + (i + 1));
                    }
                }
            }
        }
    }

    private static void rasterExports(Context context, ContentResolver resolver, File target) throws IOException {
        Uri document = Uri.parse("content://app.crossdraw.inkpreview.probe/exports");
        try (InkEngine editor = new InkEngine(); InkEngine copy = new InkEngine()) {
            Intent insert = MainActivity.documentIntent(context, MainActivity.INSERT_PNG);
            if (!Intent.ACTION_OPEN_DOCUMENT.equals(insert.getAction()) || !"image/png".equals(insert.getType())
                || !insert.hasCategory(Intent.CATEGORY_OPENABLE)) throw new AssertionError("Wrong PNG input picker");
            Files.write(target.toPath(), RasterProbe.flatPsd());
            editor.decode(ProjectFiles.open(resolver, document));
            if (editor.width() != 64 || editor.height() != 48 || !editor.isRaster(0)) {
                throw new AssertionError("PSD provider import lost dimensions");
            }
            byte[] png = editor.png();
            Files.write(target.toPath(), png);
            int pasted = editor.pastePng(ProjectFiles.open(resolver, document));
            if (pasted != 1 || !editor.isRaster(pasted) || !Arrays.equals(Files.readAllBytes(target.toPath()), png)) {
                throw new AssertionError("Provider PNG insertion failed or changed original");
            }
            editor.undo();
            editor.toggleLayer(0);
            int layer = editor.newRaster();
            editor.setBrush(0xc54437, 16);
            editor.beginRaster(layer, 10, 10, 1, false, 0, 1, false);
            if (!editor.end()) throw new AssertionError("Paint not committed");
            String[] types = {"image/png", "image/svg+xml", "image/png", "image/vnd.adobe.photoshop",
                "application/pdf", "image/jpeg", "image/webp", "image/tiff", "image/gif", "image/gif", "application/pdf",
                "image/apng"};
            String[] endings = {".png", ".svg", ".png", ".psd", ".pdf", ".jpg", ".webp", ".tiff", ".gif", ".gif", ".pdf",
                ".apng"};
            for (MainActivity.Output format : MainActivity.Output.values()) {
                if (format == MainActivity.Output.ANIMATION) {
                    editor.captureFrame(120);
                    editor.toggleLayer(layer);
                    editor.captureFrame(240);
                }
                int i = format.ordinal();
                Intent intent = MainActivity.documentIntent(context, MainActivity.PNG + i);
                if (!types[i].equals(intent.getType()) || !Intent.ACTION_CREATE_DOCUMENT.equals(intent.getAction())
                    || !intent.getStringExtra(Intent.EXTRA_TITLE).endsWith(endings[i])) {
                    throw new AssertionError("Bad export intent " + format);
                }
                byte[] bytes = format.encode(editor);
                Files.write(target.toPath(), new byte[0]);
                ProjectFiles.saveCopy(resolver, null, document, bytes);
                byte[] saved = ProjectFiles.open(resolver, document);
                if (saved.length == 0 || !Arrays.equals(saved, bytes)) throw new AssertionError("Bad " + format);
                if (!Arrays.equals(saved, MainActivity.exportCopy(editor.encode(), format))) {
                    throw new AssertionError("Export snapshot differs from provider copy " + format);
                }
                if (format == MainActivity.Output.PAGES) {
                    if (!context.getString(R.string.export_pages).equals(intent.getStringExtra(Intent.EXTRA_TITLE))) {
                        throw new AssertionError("Wrong timeline PDF name");
                    }
                    checkPages(target);
                }
                if (format == MainActivity.Output.APNG) {
                    if (!context.getString(R.string.export_apng).equals(intent.getStringExtra(Intent.EXTRA_TITLE))) {
                        throw new AssertionError("Wrong APNG name");
                    }
                    if (editor.frameCount() != 2) throw new AssertionError("APNG export changed the timeline");
                    checkApng(saved);
                }
                if (format == MainActivity.Output.PSD) {
                    copy.decode(saved);
                    if (copy.layerCount() != 2 || copy.layerVisible(0) || !Arrays.equals(copy.png(), editor.png())) {
                        throw new AssertionError("Provider PSD layers or pixels");
                    }
                }
                if (format == MainActivity.Output.ALPHA || format == MainActivity.Output.WEBP) {
                    Bitmap decoded = BitmapFactory.decodeByteArray(saved, 0, saved.length);
                    if (decoded.getPixel(10,10) != 0xffc54437 || decoded.getPixel(63,47) != 0) {
                        throw new AssertionError("Transparency lost in " + format);
                    }
                }
            }
        }
    }

    static void run(Context context) throws IOException, XmlPullParserException {
        failures(context);
        File target = File.createTempFile("probe", ".crow", context.getCacheDir());
        try (InkEngine original = new InkEngine(); InkEngine reopened = new InkEngine()) {
            ProviderProbe provider = new ProviderProbe(target);
            ProviderInfo info = new ProviderInfo();
            info.authority = "app.crossdraw.inkpreview.probe";
            provider.attachInfo(context, info);
            ContentResolver resolver = ContentResolver.wrap(provider);
            Uri uri = Uri.parse("content://" + info.authority + "/copy");
            original.begin(10, 10, .25f, 0);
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
                if (!(rejected instanceof ProjectFiles.Problem problem) || problem.reason != R.string.incomplete) throw rejected;
            }
            original.setBrush(0xC54437, 20);
            original.begin(35, 210, 1, 0);
            original.push(90, 210, 1);
            if (!original.end()) throw new AssertionError("Colored brush rejected");
            export(context, resolver, target, original, MainActivity.PNG);
            export(context, resolver, target, original, MainActivity.SVG);
            rasterExports(context, resolver, target);
        } finally {
            Files.delete(target.toPath());
        }
    }
}
