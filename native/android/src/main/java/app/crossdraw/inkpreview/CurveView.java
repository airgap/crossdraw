package app.crossdraw.inkpreview;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.Rect;
import android.os.Build;
import android.os.Bundle;
import android.util.AttributeSet;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.TextView;
import java.io.IOException;
import java.util.function.Consumer;

public final class CurveView extends View {
    private static final int[] NAMES = {R.string.curve_control1, R.string.curve_control2, R.string.curve_anchor};
    private static final int[] SNAP = {R.id.curve_guides, R.id.curve_board, R.id.curve_grid, R.id.curve_pixels};
    private static final int GRID = 16;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path path = new Path();
    private final float dp;
    private final int slop;
    private final CheckBox[] options = new CheckBox[SNAP.length];
    private Button select;
    private TextView position;
    private InkEngine.LayerEdit edit;
    private Consumer<Boolean> changed;
    private Consumer<String> error;
    private int selected, hovered = -1, pointer = -1, flags;
    private double[] points, preview, guides, board;
    private float downX, downY;
    private double zoom = 1, offsetX, offsetY, gridX, gridY;

    public CurveView(Context context, AttributeSet attrs) {
        super(context, attrs);
        dp = getResources().getDisplayMetrics().density;
        slop = ViewConfiguration.get(context).getScaledTouchSlop();
    }

    void bind(View panel, InkEngine.LayerEdit edit, int control, int flags,
              Consumer<Boolean> changed, Consumer<String> error) throws IOException {
        this.edit = edit;
        this.changed = changed;
        this.error = error;
        position = panel.findViewById(R.id.curve_position);
        select = panel.findViewById(R.id.curve_select);
        select.setOnClickListener(v -> {
            choose((selected + 1) % NAMES.length);
            requestFocus();
        });
        refresh(control);
        for (int i = 0; i < SNAP.length; i++) {
            int mask = 1 << i;
            CheckBox option = panel.findViewById(SNAP[i]);
            options[i] = option;
            option.setChecked((flags & mask) != 0);
            option.setOnClickListener(v -> {
                if (!configure(this.flags ^ mask)) option.toggle();
            });
        }
        if (!configure(flags)) for (CheckBox option : options) option.setChecked(false);
    }

    int selected() { return selected; }
    int snapFlags() { return flags; }

    private boolean configure(int value) {
        try {
            double[] check = edit.curveSnap(0, 0, value, 1, 8 * dp, GRID);
            double[] verticalAndHorizontal = (value & 1) != 0 ? edit.snapLines(true) : null;
            board = (value & 2) != 0 ? edit.snapLines(false) : null;
            guides = verticalAndHorizontal;
            flags = value;
            gridX = check[4];
            gridY = check[5];
            invalidate();
            return true;
        } catch (IOException problem) {
            error.accept(problem.getMessage());
            return false;
        }
    }

    void refresh(int control) throws IOException {
        points = edit.curvePoints();
        choose(control);
        fit();
    }

    private void choose(int control) {
        selected = control;
        select.setText(NAMES[control]);
        describe();
    }

    private void describe() {
        String name = getResources().getString(NAMES[selected]);
        String label = getResources().getString(R.string.curve_point, name, x(selected), y(selected));
        position.setText(label);
        setContentDescription(label);
        invalidate();
    }

    private double x(int i) { return selected == i && preview != null ? preview[0] : points[2*i]; }
    private double y(int i) { return selected == i && preview != null ? preview[1] : points[2*i+1]; }
    float screenX(double x) { return (float)(offsetX + zoom * x); }
    float screenY(double y) { return (float)(offsetY + zoom * y); }
    private float px(int i) { return screenX(x(i)); }
    private float py(int i) { return screenY(y(i)); }

    private void fit() {
        double left = x(0), right = left, top = y(0), bottom = top;
        for (int i = 1; i < 4; i++) {
            left = Math.min(left, x(i));
            right = Math.max(right, x(i));
            top = Math.min(top, y(i));
            bottom = Math.max(bottom, y(i));
        }
        double margin = Math.min(40 * dp, Math.min(getWidth(), getHeight()) / 5.);
        zoom = Math.min(Math.max(1, getWidth() - 2*margin) / Math.max(48, right-left),
            Math.max(1, getHeight() - 2*margin) / Math.max(48, bottom-top));
        offsetX = (getWidth() - zoom * (left + right)) / 2;
        offsetY = (getHeight() - zoom * (top + bottom)) / 2;
        invalidate();
    }

    @Override protected void onSizeChanged(int w, int h, int oldW, int oldH) {
        cancel();
        fit();
    }

    @Override public void onWindowFocusChanged(boolean focus) {
        super.onWindowFocusChanged(focus);
        if (!focus) cancel();
    }

    @Override protected void onFocusChanged(boolean focus, int direction, Rect previous) {
        super.onFocusChanged(focus, direction, previous);
        if (!focus) cancel();
        invalidate();
    }

    private void drawTargets(Canvas canvas, double[] lines, int color) {
        paint.setColor(color);
        for (int i = 1; i < lines.length; i++) {
            if (i <= lines[0]) {
                float x = screenX(lines[i]);
                if (x >= 0 && x <= getWidth()) canvas.drawLine(x, 0, x, getHeight(), paint);
            } else {
                float y = screenY(lines[i]);
                if (y >= 0 && y <= getHeight()) canvas.drawLine(0, y, getWidth(), y, paint);
            }
        }
    }

    @Override protected void onDraw(Canvas canvas) {
        super.onDraw(canvas);
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeWidth(dp);
        if ((flags & 4) != 0) {
            paint.setColor(0xff36475a);
            // Keep the grid legible on very large curves without changing the snap interval.
            double step = zoom * GRID;
            while (step < dp * 6) step *= 2;
            for (double v = screenX(gridX) % step; v < getWidth(); v += step)
                canvas.drawLine((float)v, 0, (float)v, getHeight(), paint);
            for (double v = screenY(gridY) % step; v < getHeight(); v += step)
                canvas.drawLine(0, (float)v, getWidth(), (float)v, paint);
        }
        if (board != null) drawTargets(canvas, board, 0xff7289c8);
        if (guides != null) drawTargets(canvas, guides, 0xffae80be);
        paint.setColor(0xff94a9c0);
        canvas.drawLine(px(3), py(3), px(0), py(0), paint);
        canvas.drawLine(px(2), py(2), px(1), py(1), paint);
        if (preview != null) {
            paint.setColor(0xffffb45a);
            if (preview[2] != 0) canvas.drawLine(px(selected), 0, px(selected), getHeight(), paint);
            if (preview[3] != 0) canvas.drawLine(0, py(selected), getWidth(), py(selected), paint);
        }
        path.rewind();
        path.moveTo(px(3), py(3));
        path.cubicTo(px(0), py(0), px(1), py(1), px(2), py(2));
        paint.setColor(0xff69e6e0);
        paint.setStrokeWidth(3 * dp);
        canvas.drawPath(path, paint);
        paint.setStyle(Paint.Style.FILL);
        paint.setColor(0xff94a9c0);
        canvas.drawRect(px(3)-4*dp, py(3)-4*dp, px(3)+4*dp, py(3)+4*dp, paint);
        for (int i = 0; i < 3; i++) {
            paint.setColor(i == selected ? 0xffffb45a : 0xffeaf5ff);
            float r = (i == hovered ? 10 : 7) * dp;
            if (i < 2) canvas.drawCircle(px(i), py(i), r, paint);
            else canvas.drawRect(px(i)-r, py(i)-r, px(i)+r, py(i)+r, paint);
        }
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeWidth(2 * dp);
        paint.setColor(0xffffb45a);
        canvas.drawCircle(px(selected), py(selected), 14 * dp, paint);
        if (isFocused()) canvas.drawRect(dp, dp, getWidth()-dp, getHeight()-dp, paint);
    }

    private int hit(MotionEvent event) {
        if (event.getToolType(0) == MotionEvent.TOOL_TYPE_ERASER ||
            (event.getButtonState() & ~MotionEvent.BUTTON_PRIMARY) != 0) return -1;
        int best = -1;
        double distance = 24 * dp;
        for (int j = 0; j < 3; j++) {
            int i = (selected + j) % 3;
            double d = Math.hypot(event.getX()-px(i), event.getY()-py(i));
            if (d < distance) {
                distance = d;
                best = i;
            }
        }
        return best;
    }

    @Override public boolean onHoverEvent(MotionEvent event) {
        hovered = event.getActionMasked() == MotionEvent.ACTION_HOVER_EXIT || pointer >= 0 ? -1 : hit(event);
        invalidate();
        return super.onHoverEvent(event) || hovered >= 0;
    }

    private void contact(int id) {
        pointer = id;
        position.setAccessibilityLiveRegion(id < 0 ? ACCESSIBILITY_LIVE_REGION_POLITE : ACCESSIBILITY_LIVE_REGION_NONE);
        hovered = -1;
        preview = null;
        for (CheckBox option : options) option.setEnabled(id < 0);
        select.setEnabled(id < 0);
        changed.accept(id >= 0);
        describe();
    }

    void cancel() {
        if (pointer >= 0) contact(-1);
    }

    private void move(double x, double y) throws IOException {
        edit.curveMove(selected, x, y);
        points[selected * 2] = x;
        points[selected * 2 + 1] = y;
        if (px(selected) < 12*dp || py(selected) < 12*dp ||
            px(selected) > getWidth()-12*dp || py(selected) > getHeight()-12*dp) fit();
    }

    @Override public boolean onTouchEvent(MotionEvent event) {
        int action = event.getActionMasked();
        if (action == MotionEvent.ACTION_CANCEL || event.getPointerCount() != 1
            || (Build.VERSION.SDK_INT >= 33 && (event.getFlags() & MotionEvent.FLAG_CANCELED) != 0)) {
            cancel();
            return true;
        }
        if (action == MotionEvent.ACTION_DOWN) {
            cancel();
            int point = hit(event);
            if (point < 0) return false;
            requestFocus();
            choose(point);
            downX = event.getX();
            downY = event.getY();
            contact(event.getPointerId(0));
            return true;
        }
        if (pointer < 0 || event.getPointerId(0) != pointer) return false;
        float dx = event.getX()-downX, dy = event.getY()-downY;
        try {
            // Only pointer-up publishes the pending control point to history.
            if (preview != null || Math.hypot(dx, dy) > slop) {
                preview = edit.curveSnap(points[2*selected]+dx/zoom, points[2*selected+1]+dy/zoom,
                    flags, zoom, 8 * dp, GRID);
                describe();
            }
            if (action == MotionEvent.ACTION_UP) {
                if (preview == null) performClick();
                else move(preview[0], preview[1]);
                contact(-1);
            }
        } catch (IOException problem) {
            cancel();
            error.accept(problem.getMessage());
        }
        return true;
    }

    @Override public boolean performClick() {
        super.performClick();
        return true;
    }

    @Override public boolean onKeyDown(int code, KeyEvent event) {
        if (pointer >= 0 || event.isAltPressed() || event.isCtrlPressed() || event.isMetaPressed())
            return super.onKeyDown(code, event);
        if (code >= KeyEvent.KEYCODE_1 && code <= KeyEvent.KEYCODE_3) {
            choose(code - KeyEvent.KEYCODE_1);
            return true;
        }
        if (code == KeyEvent.KEYCODE_DPAD_CENTER || code == KeyEvent.KEYCODE_ENTER) {
            if (event.getRepeatCount() == 0) select.requestFocus();
            return true;
        }
        int step = event.isShiftPressed() ? 10 : 1;
        int dx = 0, dy = 0;
        switch (code) {
            case KeyEvent.KEYCODE_DPAD_LEFT -> dx = -step;
            case KeyEvent.KEYCODE_DPAD_RIGHT -> dx = step;
            case KeyEvent.KEYCODE_DPAD_UP -> dy = -step;
            case KeyEvent.KEYCODE_DPAD_DOWN -> dy = step;
            default -> { return super.onKeyDown(code, event); }
        }
        nudge(dx, dy);
        return true;
    }

    private void nudge(int dx, int dy) {
        try {
            move(x(selected) + dx, y(selected) + dy);
            describe();
            changed.accept(false);
        } catch (IOException problem) {
            error.accept(problem.getMessage());
        }
    }

    @Override public void onInitializeAccessibilityNodeInfo(AccessibilityNodeInfo info) {
        super.onInitializeAccessibilityNodeInfo(info);
        if (pointer >= 0) return;
        for (int id : new int[]{R.string.curve_next, R.string.curve_left, R.string.curve_right,
                R.string.curve_up, R.string.curve_down}) {
            info.addAction(new AccessibilityNodeInfo.AccessibilityAction(id, getResources().getString(id)));
        }
    }

    @Override public boolean performAccessibilityAction(int action, Bundle args) {
        if (pointer < 0) {
            if (action == R.string.curve_next) choose((selected + 1) % NAMES.length);
            else if (action == R.string.curve_left) nudge(-1, 0);
            else if (action == R.string.curve_right) nudge(1, 0);
            else if (action == R.string.curve_up) nudge(0, -1);
            else if (action == R.string.curve_down) nudge(0, 1);
            else return super.performAccessibilityAction(action, args);
            return true;
        }
        return super.performAccessibilityAction(action, args);
    }
}
