package com.crossdraw.app;

import android.view.MotionEvent;

final class PenCounters {
    int penSamples;
    int historicalSamples;
    int genericMotionSamples;
    int tiltSamples;
    int pressureSamples;
    int hoverSamples;
    int primaryButtonSamples;
    int secondaryButtonSamples;
    int eraserSamples;
    int touchContacts;

    void touch(int action, int actionTool) {
        // Other fingers in a multi-pointer batch are continuing contacts.
        if (actionTool == MotionEvent.TOOL_TYPE_FINGER &&
                (action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_POINTER_DOWN)) {
            touchContacts++;
        }
    }

    void record(int tool, int action, boolean generic, boolean historical, int buttons, float tilt, float pressure) {
        penSamples++;
        if (historical) historicalSamples++;
        if (generic) genericMotionSamples++;
        if (tilt > 0) tiltSamples++;
        if (pressure > 0) pressureSamples++;
        if (action == MotionEvent.ACTION_HOVER_ENTER || action == MotionEvent.ACTION_HOVER_MOVE ||
                action == MotionEvent.ACTION_HOVER_EXIT) hoverSamples++;
        if ((buttons & MotionEvent.BUTTON_STYLUS_PRIMARY) != 0) primaryButtonSamples++;
        if ((buttons & MotionEvent.BUTTON_STYLUS_SECONDARY) != 0) secondaryButtonSamples++;
        if (tool == MotionEvent.TOOL_TYPE_ERASER) eraserSamples++;
    }
}
