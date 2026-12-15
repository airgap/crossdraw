package com.crossdraw.app;

import android.graphics.Color;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.LayerDrawable;
import android.os.Build;
import android.os.Bundle;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.webkit.WebView;
import com.getcapacitor.BridgeActivity;
import com.getcapacitor.JSObject;
import com.getcapacitor.WebViewListener;

public class MainActivity extends BridgeActivity {
    private static final int BARREL = MotionEvent.BUTTON_STYLUS_PRIMARY | MotionEvent.BUTTON_STYLUS_SECONDARY;
    private final PenDiagnostics diagnostics = new PenDiagnostics();
    private boolean touching;
    private int barrelPointer = MotionEvent.INVALID_POINTER_ID;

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
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.VANILLA_ICE_CREAM) paintCaptionBlack();
    }

    // Desktop windows (DeX, freeform) draw a caption bar over edge-to-edge apps. Its system background is
    // replaced by a black layer sized to the caption inset, and the content moves below it. Phones report
    // no caption inset, so their padding, background and insets stay untouched.
    private void paintCaptionBlack() {
        View content = findViewById(android.R.id.content);
        LayerDrawable strip = new LayerDrawable(new ColorDrawable[] { new ColorDrawable(Color.BLACK) });
        strip.setLayerGravity(0, Gravity.TOP | Gravity.FILL_HORIZONTAL);
        strip.setLayerHeight(0, 0);
        content.setOnApplyWindowInsetsListener((v, insets) -> {
            int caption = insets.getInsets(WindowInsets.Type.captionBar()).top;
            if (strip.getLayerHeight(0) != caption) strip.setLayerHeight(0, caption);
            // setPadding and setBackground already skip relayout when nothing changed.
            v.setPadding(v.getPaddingLeft(), caption, v.getPaddingRight(), v.getPaddingBottom());
            v.setBackground(caption > 0 ? strip : null);
            // Children must not reserve the caption again (SystemBars turns these into the safe-area CSS).
            return insets.inset(0, caption, 0, 0);
        });
        // LIGHT_CAPTION_BARS is masked but not set, so the caption buttons draw light over the black layer.
        getWindow().getInsetsController().setSystemBarsAppearance(
            WindowInsetsController.APPEARANCE_TRANSPARENT_CAPTION_BAR_BACKGROUND,
            WindowInsetsController.APPEARANCE_TRANSPARENT_CAPTION_BAR_BACKGROUND
                | WindowInsetsController.APPEARANCE_LIGHT_CAPTION_BARS);
    }

    @Override
    public boolean dispatchTouchEvent(MotionEvent event) {
        diagnostics.observe(event, false);
        int action = event.getActionMasked();
        int index = event.getActionIndex();
        touching = action != MotionEvent.ACTION_UP && action != MotionEvent.ACTION_CANCEL;
        if (action == MotionEvent.ACTION_DOWN) barrelPointer = MotionEvent.INVALID_POINTER_ID;
        // WebView consumes the primary barrel press and reports the secondary as ordinary ink.
        // Keep the eraser identity stable even when the button is released before the tip.
        if ((action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_POINTER_DOWN)
                && event.getToolType(index) == MotionEvent.TOOL_TYPE_STYLUS && (event.getButtonState() & BARREL) != 0) {
            barrelPointer = event.getPointerId(index);
        }
        int eraser = barrelPointer == MotionEvent.INVALID_POINTER_ID ? -1 : event.findPointerIndex(barrelPointer);
        if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL ||
                (action == MotionEvent.ACTION_POINTER_UP && index == eraser)) {
            barrelPointer = MotionEvent.INVALID_POINTER_ID;
        }

        int history = event.getHistorySize();
        if (eraser == -1 && (event.getButtonState() & BARREL) == 0) {
            if (history == 0) return super.dispatchTouchEvent(event);
            boolean pen = false;
            for (int i = 0; i < event.getPointerCount(); i++) {
                int tool = event.getToolType(i);
                if (tool == MotionEvent.TOOL_TYPE_STYLUS || tool == MotionEvent.TOOL_TYPE_ERASER) pen = true;
            }
            if (!pen) return super.dispatchTouchEvent(event);
        }
        // WebView drops MotionEvent history before the canvas can call getCoalescedEvents().
        int count = event.getPointerCount();
        MotionEvent.PointerProperties[] properties = new MotionEvent.PointerProperties[count];
        MotionEvent.PointerCoords[] coords = new MotionEvent.PointerCoords[count];
        for (int i = 0; i < count; i++) {
            properties[i] = new MotionEvent.PointerProperties();
            event.getPointerProperties(i, properties[i]);
            if (i == eraser) properties[i].toolType = MotionEvent.TOOL_TYPE_ERASER;
            coords[i] = new MotionEvent.PointerCoords();
        }
        boolean handled = false;
        for (int h = 0; h <= history; h++) {
            boolean current = h == history;
            for (int i = 0; i < count; i++) {
                if (current) event.getPointerCoords(i, coords[i]);
                else event.getHistoricalPointerCoords(i, h, coords[i]);
            }
            MotionEvent sample = MotionEvent.obtain(event.getDownTime(),
                current ? event.getEventTime() : event.getHistoricalEventTime(h),
                current ? event.getAction() : MotionEvent.ACTION_MOVE, count, properties, coords,
                event.getMetaState(), event.getButtonState() & ~BARREL, event.getXPrecision(), event.getYPrecision(),
                event.getDeviceId(), event.getEdgeFlags(), event.getSource(), event.getFlags());
            try {
                handled |= super.dispatchTouchEvent(sample);
            } finally {
                sample.recycle();
            }
        }
        return handled;
    }

    @Override
    public boolean dispatchGenericMotionEvent(MotionEvent event) {
        diagnostics.observe(event, true);
        int action = event.getActionMasked();
        int tool = event.getToolType(0);
        if (!touching && (tool == MotionEvent.TOOL_TYPE_STYLUS || tool == MotionEvent.TOOL_TYPE_ERASER) &&
                (action == MotionEvent.ACTION_HOVER_MOVE || action == MotionEvent.ACTION_HOVER_ENTER ||
                 action == MotionEvent.ACTION_HOVER_EXIT)) {
            WebView web = getBridge().getWebView();
            int[] origin = new int[2];
            web.getLocationInWindow(origin);
            if (web.getWidth() > 0 && web.getHeight() > 0) {
                // A WebView hover can arrive as a mouse event. Keep the stylus cursor separate from drawing.
                getBridge().triggerWindowJSEvent("crossdrawPenHover", new JSObject()
                    .put("x", (event.getX() - origin[0]) / web.getWidth())
                    .put("y", (event.getY() - origin[1]) / web.getHeight())
                    .put("exit", action == MotionEvent.ACTION_HOVER_EXIT)
                    .put("erase", tool == MotionEvent.TOOL_TYPE_ERASER || (event.getButtonState() & BARREL) != 0)
                    .toString());
            }
        }
        return super.dispatchGenericMotionEvent(event);
    }
}
