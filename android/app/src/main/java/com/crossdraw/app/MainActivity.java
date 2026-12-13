package com.crossdraw.app;

import android.os.Bundle;
import android.view.MotionEvent;
import android.webkit.WebView;
import com.getcapacitor.BridgeActivity;
import com.getcapacitor.WebViewListener;

public class MainActivity extends BridgeActivity {
    private final PenDiagnostics diagnostics = new PenDiagnostics();

    @Override
    protected void onCreate(Bundle state) {
        registerPlugin(ArtworkFiles.class);
        bridgeBuilder.addPluginInstance(diagnostics);
        bridgeBuilder.addWebViewListener(new WebViewListener() {
            @Override
            public void onPageStarted(WebView webView) {
                // A reload loses the WebView recording and its Stop button.
                diagnostics.discard();
            }
        });
        super.onCreate(state);
    }

    @Override
    public boolean dispatchTouchEvent(MotionEvent event) {
        diagnostics.observe(event, false);
        return super.dispatchTouchEvent(event);
    }

    @Override
    public boolean dispatchGenericMotionEvent(MotionEvent event) {
        diagnostics.observe(event, true);
        return super.dispatchGenericMotionEvent(event);
    }
}
