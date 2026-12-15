package app.crossdraw.inkpreview;

import android.app.Activity;
import android.content.ContentResolver;
import android.content.Context;
import android.content.ContextWrapper;
import android.content.Intent;
import android.content.pm.ProviderInfo;
import android.net.Uri;
import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;

final class LetteringProbe {
    static final String TEXT = "Café e\u0301 👩‍🎨\nمرحبا 世界";
    private static final String BOARD = "dfa61671-4c96-4dfd-885f-2d1ecb77a4bd";
    private static final String LAYER = "57f6a0fc-91f5-4a53-bba0-d105aec5bf7e";

    volatile LetteringActivity current;
    File original, target, replacement;
    boolean cancel;
    Runnable beforeQuery;

    Activity create() {
        return new LetteringActivity() {
            private Context documents;

            @Override public Context getApplicationContext() {
                return documents == null ? super.getApplicationContext() : documents;
            }

            @Override protected void onCreate(android.os.Bundle state) {
                super.onCreate(state);
                current = this;
            }

            @Override public void startActivityForResult(Intent intent, int request) {
                boolean open = Intent.ACTION_OPEN_DOCUMENT.equals(intent.getAction());
                boolean png = open && "image/png".equals(intent.getType());
                check(intent.hasCategory(Intent.CATEGORY_OPENABLE)
                    && (open ? (png || "*/*".equals(intent.getType()))
                        : Intent.ACTION_CREATE_DOCUMENT.equals(intent.getAction())
                            && "application/octet-stream".equals(intent.getType())
                            && getString(switch (Kind.valueOf(getIntent().getStringExtra(EXTRA_KIND))) {
                                case IMAGE -> R.string.image_copy;
                                case LINK -> R.string.link_copy;
                                case CURVE -> request == SPLIT ? R.string.curve_split_copy : R.string.curve_copy;
                                case MASK -> R.string.mask_copy;
                                case LAYER -> request == PANEL ? R.string.panel_copy : R.string.layer_copy;
                                case LETTERING -> R.string.lettering_copy;
                            }).equals(intent.getStringExtra(Intent.EXTRA_TITLE))),
                    "Invalid copy picker request");
                ProviderProbe provider = new ProviderProbe(png ? replacement : open ? original : target);
                if (png) provider.beforeQuery = beforeQuery;
                ProviderInfo info = new ProviderInfo();
                info.authority = "app.crossdraw.inkpreview.probe";
                provider.attachInfo(getApplicationContext(), info);
                ContentResolver resolver = ContentResolver.wrap(provider);
                documents = new ContextWrapper(super.getApplicationContext()) {
                    @Override public ContentResolver getContentResolver() { return resolver; }
                };
                Uri uri = Uri.parse("content://" + info.authority + (png ? "/png" : open ? "/source" : "/copy"));
                getWindow().getDecorView().post(() ->
                    onActivityResult(request, cancel ? RESULT_CANCELED : RESULT_OK, new Intent().setData(uri)));
            }
        };
    }

    static void checkCopy(byte[] original, byte[] edited) throws IOException {
        String[] fields = InkEngine.textLayers(edited);
        check(Arrays.equals(fields, new String[]{BOARD, LAYER, "Artboard 1", "Lettering", TEXT}), "Wrong text or identity");
        byte[] restored = InkEngine.editLettering(edited, BOARD, LAYER, "Hello!");
        check(Arrays.equals(original, restored), "Unrelated project data changed");
    }

    static void run(byte[] original) throws IOException {
        String[] fields = InkEngine.textLayers(original);
        check(Arrays.equals(fields, new String[]{BOARD, LAYER, "Artboard 1", "Lettering", "Hello!"}), "Wrong text inventory");
        check(Arrays.equals(original, InkEngine.editLettering(original, BOARD, LAYER, "Hello!")), "No-op changed project");
        byte[] edited = InkEngine.editLettering(original, BOARD, LAYER, TEXT);
        checkCopy(original, edited);
        check(edited.length == original.length + TEXT.getBytes(StandardCharsets.UTF_8).length - "Hello!".length() + 1, "Wrong MessagePack string header length");
        for (String invalid : new String[]{"a\u0000b", "a\rb", new String(new char[65537]).replace('\0', 'x')}) {
            try {
                InkEngine.editLettering(original, BOARD, LAYER, invalid);
                throw new AssertionError("Invalid lettering accepted");
            } catch (IOException expected) {
                check(Arrays.equals(fields, InkEngine.textLayers(original)), "Rejected text mutated original");
            }
        }
        try {
            InkEngine.editLettering(original, BOARD, "missing", TEXT);
            throw new AssertionError("Missing text layer accepted");
        } catch (IOException expected) {
            check(Arrays.equals(fields, InkEngine.textLayers(original)), "Unknown layer altered original");
        }
    }

    private static void check(boolean value, String message) {
        if (!value) throw new AssertionError(message);
    }
}
