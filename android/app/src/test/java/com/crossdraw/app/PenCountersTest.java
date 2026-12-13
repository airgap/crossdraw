package com.crossdraw.app;

import static android.view.MotionEvent.*;
import static org.junit.Assert.assertEquals;

import org.junit.Test;

public class PenCountersTest {
    @Test
    public void countsNewFingerContactsOnceAndIgnoresOtherTools() {
        PenCounters counts = new PenCounters();
        counts.touch(ACTION_DOWN, TOOL_TYPE_FINGER);
        counts.touch(ACTION_MOVE, TOOL_TYPE_FINGER);
        counts.touch(ACTION_POINTER_DOWN, TOOL_TYPE_FINGER);
        counts.touch(ACTION_POINTER_UP, TOOL_TYPE_FINGER);
        counts.touch(ACTION_UP, TOOL_TYPE_FINGER);
        counts.touch(ACTION_DOWN, TOOL_TYPE_STYLUS);
        counts.touch(ACTION_POINTER_DOWN, TOOL_TYPE_ERASER);
        counts.touch(ACTION_DOWN, TOOL_TYPE_MOUSE);
        assertEquals(2, counts.touchContacts);
        assertEquals(0, counts.penSamples);
    }

    @Test
    public void separatesHistoricalInkFromHoverAndBarrelButtons() {
        PenCounters counts = new PenCounters();
        counts.record(TOOL_TYPE_STYLUS, ACTION_MOVE, false, true, 0, 0.2f, 0.4f);
        counts.record(TOOL_TYPE_STYLUS, ACTION_MOVE, false, false, BUTTON_STYLUS_PRIMARY, 0.4f, 0.5f);
        counts.record(TOOL_TYPE_STYLUS, ACTION_HOVER_ENTER, true, false, 0, 0, 0);
        counts.record(TOOL_TYPE_STYLUS, ACTION_HOVER_MOVE, true, false, BUTTON_STYLUS_SECONDARY, 0.3f, 0);
        counts.record(TOOL_TYPE_ERASER, ACTION_DOWN, false, false, BUTTON_PRIMARY, 0, 1);
        assertEquals(5, counts.penSamples);
        assertEquals(1, counts.historicalSamples);
        assertEquals(2, counts.genericMotionSamples);
        assertEquals(3, counts.tiltSamples);
        assertEquals(3, counts.pressureSamples);
        assertEquals(2, counts.hoverSamples);
        assertEquals(1, counts.primaryButtonSamples);
        assertEquals(1, counts.secondaryButtonSamples);
        assertEquals(1, counts.eraserSamples);
        assertEquals(0, counts.touchContacts);
    }
}
