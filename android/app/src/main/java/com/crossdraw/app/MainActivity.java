package com.crossdraw.app;

import android.os.Bundle;
import android.view.MotionEvent;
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
