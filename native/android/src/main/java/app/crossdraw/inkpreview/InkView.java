package app.crossdraw.inkpreview;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.RectF;
import android.os.Build;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.widget.Toast;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.function.Consumer;

final class InkView extends View {
    private final InkEngine engine;
    private final Runnable viewportChanged;
    float zoom = 1, centerX = .5f, centerY = .5f;
    private int pinchA = -1, pinchB;
    private float startSpan, startZoom, anchorX, anchorY;
    private boolean panning;
    private float priorCenterX, priorCenterY;
    private final Consumer<Boolean> historyChanged;
    private Bitmap bitmap;
    private ByteBuffer pixels;
    private final RectF paper = new RectF();
    private final Paint paint = new Paint(Paint.FILTER_BITMAP_FLAG);
    private final Paint cursor = new Paint(Paint.ANTI_ALIAS_FLAG);
    private boolean dirty = true;
    private int pointer = MotionEvent.INVALID_POINTER_ID;
    private int contactTool;
    private boolean drawing;
    private boolean erasing;
    private boolean pendingFill;
    LassoBar lasso;
    PointDrag points;
    private InkEngine.Shape dragging;
    private final Paint outline = new Paint(Paint.ANTI_ALIAS_FLAG);
    private float x0, y0, x1, y1;
    private int seedX, seedY;
    private boolean leftPaper;
    private long strokeRevision;
    private boolean hovering;
    private float hoverX, hoverY, tilt, orientation;

    InkView(Context context, InkEngine engine, Consumer<Boolean> historyChanged, Runnable viewportChanged) {
        super(context);
        this.engine = engine;
        this.historyChanged = historyChanged;
        this.viewportChanged = viewportChanged;
        resize();
        setContentDescription(getContext().getString(R.string.drawing_surface));
        cursor.setColor(0xff086cad);
        cursor.setStyle(Paint.Style.STROKE);
        outline.setStyle(Paint.Style.STROKE);
        outline.setStrokeCap(Paint.Cap.ROUND);
        outline.setStrokeJoin(Paint.Join.ROUND);
        cursor.setStrokeWidth(getResources().getDisplayMetrics().density);
    }

    private void resize() {
        bitmap = Bitmap.createBitmap(engine.width(), engine.height(), Bitmap.Config.ARGB_8888);
        pixels = ByteBuffer.allocateDirect(bitmap.getByteCount());
        fit(getWidth(), getHeight());
    }

    @Override protected void onSizeChanged(int width, int height, int oldWidth, int oldHeight) {
        cancelInput();
        fit(width, height);
    }

    private void fit(int width, int height) {
        if (width == 0 || height == 0) return;
        float scale = zoom * Math.min(width / (float) bitmap.getWidth(), height / (float) bitmap.getHeight());
        float w = bitmap.getWidth() * scale, h = bitmap.getHeight() * scale;
        float left = w <= width ? (width - w) / 2 : Math.max(width - w, Math.min(0, width * .5f - centerX * w));
        float top = h <= height ? (height - h) / 2 : Math.max(height - h, Math.min(0, height * .5f - centerY * h));
        paper.set(left, top, left + w, top + h);
        setContentDescription(getContext().getString(R.string.surface_zoom, Math.round(100 * zoom)));
    }

    void setViewport(float factor, float x, float y) {
        zoom = Math.max(1, Math.min(16, factor));
        centerX = Math.max(0, Math.min(1, x));
        centerY = Math.max(0, Math.min(1, y));
        fit(getWidth(), getHeight());
        invalidate();
    }

    void fitPage() {
        if (hasInput()) return;
        setViewport(1, .5f, .5f);
    }

    void zoomBy(float factor) {
        if (hasInput()) return;
        setViewport(zoom * factor, centerX, centerY);
    }

    void panBy(int dx, int dy) {
        if (hasInput() || zoom == 1 || paper.isEmpty()) return;
        setViewport(zoom, (getWidth() * (.5f + .1f * dx) - paper.left) / paper.width(),
            (getHeight() * (.5f + .1f * dy) - paper.top) / paper.height());
    }

    @Override public boolean onGenericMotionEvent(MotionEvent event) {
        if (event.getActionMasked() != MotionEvent.ACTION_SCROLL || !event.isFromSource(InputDevice.SOURCE_MOUSE)
            || !KeyEvent.metaStateHasModifiers(event.getMetaState(), KeyEvent.META_CTRL_ON)) {
            return super.onGenericMotionEvent(event);
        }
        float steps = event.getAxisValue(MotionEvent.AXIS_VSCROLL);
        float x = event.getX(), y = event.getY();
        if (hasInput() || !paper.contains(x, y) || !Float.isFinite(steps)) return true;
        float next = Math.max(1, Math.min(16, zoom * (float) Math.pow(1.25, steps)));
        if (next == zoom) return true;
        if (next == 1) fitPage();
        else {
            anchorX = (x - paper.left) / paper.width();
            anchorY = (y - paper.top) / paper.height();
            position(next, x, y);
        }
        // A wheel burst should sync the settings directory only once.
        removeCallbacks(viewportChanged);
        postDelayed(viewportChanged, 180);
        return true;
    }

    void pause() {
        removeCallbacks(viewportChanged);
        cancelInput();
        viewportChanged.run();
    }

    private void position(float next, float x, float y) {
        setViewport(next, anchorX + (getWidth() * .5f - x) / (paper.width() * next / zoom),
            anchorY + (getHeight() * .5f - y) / (paper.height() * next / zoom));
    }

    private float span(MotionEvent event, int a, int b) {
        return (float) Math.hypot(event.getX(a) - event.getX(b), event.getY(a) - event.getY(b));
    }

    private static boolean stylus(int tool) {
        return tool == MotionEvent.TOOL_TYPE_STYLUS || tool == MotionEvent.TOOL_TYPE_ERASER;
    }

    private boolean navigate(MotionEvent event, int action, int index) {
        boolean replacing = action == MotionEvent.ACTION_POINTER_UP && pinching();
        if (action == MotionEvent.ACTION_POINTER_DOWN || replacing) {
            int next = index;
            if (replacing) {
                int lifted = event.getPointerId(index);
                if (lifted != pinchA && lifted != pinchB) return true;
                next = event.findPointerIndex(lifted == pinchA ? pinchB : pinchA);
            } else {
                int tool = event.getToolType(index);
                if (stylus(tool)) {
                    if (pinching()) {
                        cancelInput();
                        viewportChanged.run();
                    }
                    return false;
                }
                if (pinching()) return true;
                if (tool != MotionEvent.TOOL_TYPE_FINGER) return false;
                // The pen can still be down outside the page when another finger arrives.
                for (int i = 0; i < event.getPointerCount(); i++) {
                    int type = event.getToolType(i);
                    if (stylus(type)) return true;
                }
            }
            for (int i = 0; next >= 0 && i < event.getPointerCount(); i++) {
                if (i == index || i == next || event.getToolType(i) != MotionEvent.TOOL_TYPE_FINGER) continue;
                // Anchor the new pair on the currently displayed page to avoid a jump at handoff.
                cancelInput();
                pinchA = event.getPointerId(i);
                pinchB = event.getPointerId(next);
                startSpan = Math.max(1, span(event, i, next));
                startZoom = zoom;
                anchorX = ((event.getX(i) + event.getX(next)) * .5f - paper.left) / paper.width();
                anchorY = ((event.getY(i) + event.getY(next)) * .5f - paper.top) / paper.height();
                return true;
            }
        }
        if (pinchA < 0) return false;
        if (action == MotionEvent.ACTION_MOVE) {
            int a = event.findPointerIndex(pinchA), b = event.findPointerIndex(pinchB);
            if (a < 0 || b < 0) {
                cancelInput();
                return true;
            }
            float next = Math.max(1, Math.min(16, startZoom * span(event, a, b) / startSpan));
            position(next, (event.getX(a) + event.getX(b)) * .5f, (event.getY(a) + event.getY(b)) * .5f);
        } else if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_POINTER_UP) {
            int id = event.getPointerId(index);
            if (id == pinchA || id == pinchB) {
                pinchA = -1;
                viewportChanged.run();
            }
        }
        return true;
    }

    @Override protected void onDraw(Canvas canvas) {
        if (dirty) {
            // Transfer once per display frame, including all coalesced pen samples.
            engine.render(pixels);
            pixels.rewind();
            bitmap.copyPixelsFromBuffer(pixels);
            dirty = false;
        }
        canvas.drawBitmap(bitmap, null, paper, paint);
        if (dragging != null) {
            canvas.save();
            canvas.clipRect(paper);
            canvas.translate(paper.left, paper.top);
            canvas.scale(paper.width() / bitmap.getWidth(), paper.height() / bitmap.getHeight());
            switch (dragging) {
                case LINE -> canvas.drawLine(x0, y0, x1, y1, outline);
                case RECTANGLE -> canvas.drawRect(Math.min(x0, x1), Math.min(y0, y1),
                    Math.max(x0, x1), Math.max(y0, y1), outline);
                case ELLIPSE -> canvas.drawOval(Math.min(x0, x1), Math.min(y0, y1),
                    Math.max(x0, x1), Math.max(y0, y1), outline);
            }
            canvas.restore();
        }
        if (lasso != null) lasso.drawPolygon(canvas, paper);
        if (points != null) {
            points.draw(this, canvas, paper, cursor.getStrokeWidth(), hovering, hoverX, hoverY);
        } else if (hovering) {
            float unit = cursor.getStrokeWidth();
            if (lasso != null || ((engine.tool == InkEngine.Tool.FILL || engine.tool == InkEngine.Tool.FILL_VISIBLE) && !erasing)) {
                canvas.drawLine(hoverX - 8 * unit, hoverY, hoverX + 8 * unit, hoverY, cursor);
                canvas.drawLine(hoverX, hoverY - 8 * unit, hoverX, hoverY + 8 * unit, cursor);
            } else {
                float diameter = engine.tool == InkEngine.Tool.INK && erasing ? 12 : engine.brushSize();
                float radius = Math.max(4 * unit, diameter * paper.width() / (2 * bitmap.getWidth()));
                canvas.drawCircle(hoverX, hoverY, radius, cursor);
                if (tilt > 0) {
                    float dx = (float) Math.sin(orientation), dy = -(float) Math.cos(orientation);
                    float tip = radius + 12 * unit * (float) Math.sin(tilt);
                    canvas.drawLine(hoverX + dx * radius, hoverY + dy * radius,
                        hoverX + dx * tip, hoverY + dy * tip, cursor);
                }
                if (engine.tool.isSmudge() && !erasing) {
                    canvas.drawCircle(hoverX, hoverY, radius / 2, cursor);
                }
            }
        }
    }

    void refresh() {
        if (bitmap.getWidth() != engine.width() || bitmap.getHeight() != engine.height()) resize();
        dirty = true;
        postInvalidateOnAnimation();
    }

    boolean pinching() { return pinchA >= 0; }

    boolean panning() { return panning; }

    boolean hasInput() {
        return pointer != MotionEvent.INVALID_POINTER_ID || pinching() || panning;
    }

    boolean finishInput() {
        if (pinching() || panning || (points != null && hasInput())) return false;
        pendingFill = false;
        pointer = MotionEvent.INVALID_POINTER_ID;
        if (dragging != null) {
            InkEngine.Shape shape = dragging;
            dragging = null;
            invalidate();
            if (x0 == x1 && y0 == y1) return true;
            try {
                engine.addShape(shape.ordinal(), x0, y0, x1, y1);
                historyChanged.accept(true);
                return true;
            } catch (IOException error) {
                Toast.makeText(getContext(), error.getMessage(), Toast.LENGTH_LONG).show();
                return false;
            }
        }
        if (!drawing) return true;
        drawing = false;
        boolean committed = engine.end();
        if (committed && engine.revision() != strokeRevision) {
            historyChanged.accept(engine.tool == InkEngine.Tool.INK && !erasing);
        } else refresh();
        if (!committed) {
            Toast.makeText(getContext(), getContext().getString(R.string.stroke_limit), Toast.LENGTH_LONG).show();
        }
        return committed;
    }

    void cancelInput() {
        if (points != null) {
            points.cancel();
            invalidate();
        }
        if (panning) {
            panning = false;
            setViewport(zoom, priorCenterX, priorCenterY);
        }
        pinchA = -1;
        pendingFill = false;
        if (dragging != null) {
            dragging = null;
            invalidate();
        }
        if (drawing) {
            engine.cancel();
            drawing = false;
            refresh();
        }
        pointer = MotionEvent.INVALID_POINTER_ID;
        if (hovering) {
            hovering = false;
            invalidate();
        }
    }

    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (!focused) cancelInput();
    }

    @Override public boolean onHoverEvent(MotionEvent event) {
        if (!stylus(event.getToolType(0)) && event.getToolType(0) != MotionEvent.TOOL_TYPE_MOUSE) {
            return super.onHoverEvent(event);
        }
        if (hasInput()) return true;
        erasing = engine.eraser || event.getToolType(0) == MotionEvent.TOOL_TYPE_ERASER
            || event.isButtonPressed(MotionEvent.BUTTON_STYLUS_PRIMARY);
        cursor.setColor(erasing ? 0xffc83449 : 0xff086cad);
        hoverX = event.getX();
        hoverY = event.getY();
        tilt = event.getToolType(0) == MotionEvent.TOOL_TYPE_MOUSE ? 0 : event.getAxisValue(MotionEvent.AXIS_TILT);
        orientation = event.getOrientation();
        hovering = event.getActionMasked() != MotionEvent.ACTION_HOVER_EXIT
            && pointer == MotionEvent.INVALID_POINTER_ID
            && (points == null ? paper.contains(hoverX, hoverY) : !erasing);
        invalidate();
        return true;
    }

    private void sample(MotionEvent event, int index, int history) {
        float px = history < 0 ? event.getX(index) : event.getHistoricalX(index, history);
        float py = history < 0 ? event.getY(index) : event.getHistoricalY(index, history);
        float pressure = history < 0 ? event.getPressure(index) : event.getHistoricalPressure(index, history);
        if (leftPaper || pendingFill || (pressure <= 0 && dragging == null)) return;
        // Clamping off-page motion would drag the eraser along the edge.
        if (dragging == null && !paper.contains(px, py)) {
            leftPaper = true;
            return;
        }
        float x = Math.max(0, Math.min(bitmap.getWidth() - 1,
            (px - paper.left) * bitmap.getWidth() / paper.width()));
        float y = Math.max(0, Math.min(bitmap.getHeight() - 1,
            (py - paper.top) * bitmap.getHeight() / paper.height()));
        if (!erasing && engine.shape != null) {
            if (dragging == null) {
                dragging = engine.shape;
                x0 = x;
                y0 = y;
                outline.setStrokeWidth(engine.brushSize());
                outline.setColor(0xff000000 | engine.brushColor());
            }
            x1 = x;
            y1 = y;
            invalidate();
            return;
        }
        boolean textured = engine.tool == InkEngine.Tool.TEXTURE && !erasing;
        float tiltX = 0, tiltY = 0;
        if (textured && stylus(contactTool)) {
            // Android reports inclination from vertical and azimuth clockwise from screen up.
            double degrees = Math.toDegrees(history < 0 ? event.getAxisValue(MotionEvent.AXIS_TILT, index)
                : event.getHistoricalAxisValue(MotionEvent.AXIS_TILT, index, history));
            float azimuth = history < 0 ? event.getOrientation(index) : event.getHistoricalOrientation(index, history);
            tiltX = (float) (degrees * Math.sin(azimuth));
            tiltY = (float) (-degrees * Math.cos(azimuth));
        }
        if (drawing) {
            if (textured) engine.pushPen(x, y, pressure, tiltX, tiltY);
            else engine.push(x, y, pressure);
        } else {
            strokeRevision = engine.revision();
            if ((engine.tool == InkEngine.Tool.FILL || engine.tool == InkEngine.Tool.FILL_VISIBLE) && !erasing) {
                // A palm cancellation must never leave a flood fill behind.
                pendingFill = true;
                seedX = (int) x;
                seedY = (int) y;
                return;
            }
            if (engine.tool != InkEngine.Tool.INK) {
                try {
                    if (textured) {
                        engine.beginTexture(engine.paintLayer, x, y, pressure, tiltX, tiltY, engine.softness,
                            engine.paintOpacity, engine.alphaLock, engine.dynamics.json());
                    } else if (engine.tool == InkEngine.Tool.MIXER && !erasing) {
                        engine.beginMixer(engine.paintLayer, x, y, engine.mixerAlphaLock, engine.mixer.json());
                    } else if (engine.tool.isSmudge() && !erasing) {
                        InkEngine.Smudge settings = engine.smudge();
                        if (engine.tool == InkEngine.Tool.WEB_SMUDGE) {
                            engine.beginWebSmudge(engine.paintLayer, x, y, settings.softness(), settings.strength(),
                                settings.alphaLock(), 0.25);
                        } else {
                            engine.beginSmudge(engine.paintLayer, x, y, pressure, settings.softness(), settings.strength(),
                                settings.alphaLock());
                        }
                    } else {
                        engine.beginRaster(engine.paintLayer, x, y, pressure, erasing, engine.softness,
                            engine.paintOpacity, engine.alphaLock);
                    }
                } catch (IOException error) {
                    leftPaper = true;
                    Toast.makeText(getContext(), error.getMessage(), Toast.LENGTH_LONG).show();
                    return;
                }
            } else if (erasing) engine.beginErase(x, y);
            else engine.begin(x, y, pressure, engine.inkSmoothing);
            drawing = true;
        }
    }

    @SuppressLint("ClickableViewAccessibility")
    @Override public boolean onTouchEvent(MotionEvent event) {
        int action = event.getActionMasked();
        int index = event.getActionIndex();
        if (event.getToolType(index) == MotionEvent.TOOL_TYPE_MOUSE) {
            // Mouse and pen events can reuse a pointer ID on different input devices.
            if ((pointer != MotionEvent.INVALID_POINTER_ID && contactTool != MotionEvent.TOOL_TYPE_MOUSE)
                || pinching()) return true;
            if (panning && (action == MotionEvent.ACTION_MOVE || action == MotionEvent.ACTION_UP)) {
                if (Build.VERSION.SDK_INT >= 33 && (event.getFlags() & MotionEvent.FLAG_CANCELED) != 0) {
                    cancelInput();
                    return true;
                }
                position(zoom, event.getX(), event.getY());
                if (action == MotionEvent.ACTION_UP) {
                    panning = false;
                    viewportChanged.run();
                }
                return true;
            }
        }
        if (action == MotionEvent.ACTION_CANCEL) {
            cancelInput();
            return true;
        }
        if (action == MotionEvent.ACTION_DOWN) cancelInput();
        if (navigate(event, action, index)) return true;
        if (action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_POINTER_DOWN) {
            int tool = event.getToolType(index);
            if (tool == MotionEvent.TOOL_TYPE_MOUSE && !event.isButtonPressed(MotionEvent.BUTTON_PRIMARY)) {
                if (action == MotionEvent.ACTION_DOWN && event.getButtonState() == MotionEvent.BUTTON_TERTIARY
                    && zoom > 1 && paper.contains(event.getX(), event.getY())) {
                    panning = true;
                    priorCenterX = centerX;
                    priorCenterY = centerY;
                    anchorX = (event.getX() - paper.left) / paper.width();
                    anchorY = (event.getY() - paper.top) / paper.height();
                }
                return true;
            }
            if (pointer != MotionEvent.INVALID_POINTER_ID && (stylus(contactTool) || !stylus(tool))) return true;
            // A pen landing in the gutter still identifies the pending finger as a palm.
            cancelInput();
            if (points == null && !paper.contains(event.getX(index), event.getY(index))) return true;
            contactTool = tool;
            leftPaper = false;
            // Releasing a barrel button mid-stroke must not switch back to ink.
            erasing = engine.eraser || tool == MotionEvent.TOOL_TYPE_ERASER
                || (stylus(tool) && event.isButtonPressed(MotionEvent.BUTTON_STYLUS_PRIMARY));
            pointer = event.getPointerId(index);
            requestUnbufferedDispatch(event);
        } else if (action == MotionEvent.ACTION_MOVE) {
            if (pointer == MotionEvent.INVALID_POINTER_ID) return true;
            index = event.findPointerIndex(pointer);
            if (index < 0) {
                cancelInput();
                return true;
            }
        } else if (action == MotionEvent.ACTION_POINTER_UP || action == MotionEvent.ACTION_UP) {
            if (event.getPointerId(index) != pointer) return true;
            if (Build.VERSION.SDK_INT >= 33 && (event.getFlags() & MotionEvent.FLAG_CANCELED) != 0) {
                cancelInput();
                return true;
            }
        } else {
            return true;
        }

        if (points != null) {
            float px = event.getX(index), py = event.getY(index);
            if (px < 0 || py < 0 || px > getWidth() || py > getHeight()
                    || event.getToolType(index) == MotionEvent.TOOL_TYPE_ERASER
                    || event.isButtonPressed(MotionEvent.BUTTON_STYLUS_PRIMARY)) {
                cancelInput();
                return true;
            }
            if (action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_POINTER_DOWN) {
                boolean finger = contactTool == MotionEvent.TOOL_TYPE_FINGER;
                float unit = cursor.getStrokeWidth();
                if (!erasing) points.begin(this, paper, px, py, (finger ? 24 : 12) * unit, (finger ? 6 : 1) * unit);
            } else {
                points.move(paper, px, py);
                if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_POINTER_UP) {
                    pointer = MotionEvent.INVALID_POINTER_ID;
                    try {
                        if (points.commit(engine)) historyChanged.accept(false);
                    } catch (IOException error) {
                        Toast.makeText(getContext(), error.getMessage(), Toast.LENGTH_LONG).show();
                    }
                }
            }
            invalidate();
            return true;
        }

        if (lasso != null) {
            if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_POINTER_UP) {
                float x = event.getX(index), y = event.getY(index);
                pointer = MotionEvent.INVALID_POINTER_ID;
                if (paper.contains(x, y)) {
                    lasso.append((x - paper.left) * bitmap.getWidth() / paper.width(),
                        (y - paper.top) * bitmap.getHeight() / paper.height());
                }
            }
            return true;
        }

        for (int i = 0; i < event.getHistorySize(); i++) {
            sample(event, index, i);
        }
        sample(event, index, -1);
        // A coalesced packet needs one redraw request, even with many historical samples.
        if (drawing) refresh();
        if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_POINTER_UP) {
            if (pendingFill && paper.contains(event.getX(index), event.getY(index))) {
                try {
                    if (!engine.fill.equals(InkEngine.Fill.DEFAULT)) {
                        engine.fillWithin(engine.paintLayer, seedX, seedY, engine.fill.tolerance(), engine.fill.gap(),
                            engine.fill.expand(), engine.tool == InkEngine.Tool.FILL_VISIBLE, engine.paintOpacity,
                            engine.alphaLock);
                    } else if (engine.tool == InkEngine.Tool.FILL_VISIBLE) {
                        engine.fillVisible(engine.paintLayer, seedX, seedY, engine.paintOpacity, engine.alphaLock);
                    } else {
                        engine.fillRaster(engine.paintLayer, seedX, seedY, engine.paintOpacity, engine.alphaLock);
                    }
                    if (engine.revision() != strokeRevision) historyChanged.accept(false);
                } catch (IOException error) {
                    Toast.makeText(getContext(), error.getMessage(), Toast.LENGTH_LONG).show();
                }
            }
            finishInput();
        }
        return true;
    }
}
