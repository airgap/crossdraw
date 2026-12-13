package com.crossdraw.app;

import android.view.MotionEvent;
import com.getcapacitor.JSObject;
import com.getcapacitor.Plugin;
import com.getcapacitor.PluginCall;
import com.getcapacitor.PluginMethod;
import com.getcapacitor.annotation.CapacitorPlugin;

@CapacitorPlugin(name = "PenDiagnostics")
public final class PenDiagnostics extends Plugin {
    // Activity dispatch runs on the UI thread. Start and stop there too so a batch
    // of historical samples can never straddle two recordings.
    private PenCounters counters;

    @PluginMethod
    public void start(PluginCall call) {
        getActivity().runOnUiThread(() -> {
            counters = new PenCounters();
            call.resolve();
        });
    }

    @PluginMethod
    public void stop(PluginCall call) {
        getActivity().runOnUiThread(() -> {
            PenCounters c = counters;
            if (c == null) {
                call.reject("No active Android pen recording.");
                return;
            }
            discard();
            call.resolve(new JSObject()
                .put("penSamples", c.penSamples)
                .put("historicalSamples", c.historicalSamples)
                .put("genericMotionSamples", c.genericMotionSamples)
                .put("tiltSamples", c.tiltSamples)
                .put("pressureSamples", c.pressureSamples)
                .put("hoverSamples", c.hoverSamples)
                .put("primaryButtonSamples", c.primaryButtonSamples)
                .put("secondaryButtonSamples", c.secondaryButtonSamples)
                .put("eraserSamples", c.eraserSamples)
                .put("touchContacts", c.touchContacts));
        });
    }

    void discard() {
        counters = null;
    }

    void observe(MotionEvent event, boolean generic) {
        if (counters == null) return;
        int action = event.getActionMasked();
        if (!generic) counters.touch(action, event.getToolType(event.getActionIndex()));
        for (int i = 0; i < event.getPointerCount(); i++) {
            int tool = event.getToolType(i);
            if (tool != MotionEvent.TOOL_TYPE_STYLUS && tool != MotionEvent.TOOL_TYPE_ERASER) continue;
            // Android supplies button state for the current event only.
            for (int h = 0; h < event.getHistorySize(); h++) {
                counters.record(tool, action, generic, true, 0,
                    event.getHistoricalAxisValue(MotionEvent.AXIS_TILT, i, h), event.getHistoricalPressure(i, h));
            }
            counters.record(tool, action, generic, false, event.getButtonState(),
                event.getAxisValue(MotionEvent.AXIS_TILT, i), event.getPressure(i));
        }
    }
}
