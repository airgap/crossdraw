package app.crossdraw.inkpreview;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.RectF;
import android.os.Build;
import android.view.MotionEvent;
import android.view.View;
import android.widget.Toast;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.function.Consumer;

final class InkView extends View {
    private final InkEngine engine;
    private final Consumer<Boolean> historyChanged;
    private Bitmap bitmap;
    private ByteBuffer pixels;
    private final RectF paper = new RectF();
    private final Paint paint = new Paint(Paint.FILTER_BITMAP_FLAG);
    private final Paint cursor = new Paint(Paint.ANTI_ALIAS_FLAG);
    private boolean dirty = true;
    private int pointer = MotionEvent.INVALID_POINTER_ID;
    private boolean pen;
    private boolean drawing;
    private boolean erasing;
    private boolean pendingFill;
    private int seedX, seedY;
    private boolean leftPaper;
    private long strokeRevision;
    private boolean hovering;
    private float hoverX, hoverY;

    InkView(Context context, InkEngine engine, Consumer<Boolean> historyChanged) {
        super(context);
        this.engine = engine;
        this.historyChanged = historyChanged;
        resize();
        setContentDescription(getContext().getString(R.string.drawing_surface));
        cursor.setColor(0xff086cad);
        cursor.setStyle(Paint.Style.STROKE);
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
        float scale = Math.min(width / (float) bitmap.getWidth(), height / (float) bitmap.getHeight());
        float x = (width - bitmap.getWidth() * scale) / 2;
        float y = (height - bitmap.getHeight() * scale) / 2;
        paper.set(x, y, width - x, height - y);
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
        if (hovering) {
            float unit = cursor.getStrokeWidth();
            if (engine.tool == InkEngine.Tool.FILL && !erasing) {
                canvas.drawLine(hoverX - 8 * unit, hoverY, hoverX + 8 * unit, hoverY, cursor);
                canvas.drawLine(hoverX, hoverY - 8 * unit, hoverX, hoverY + 8 * unit, cursor);
            } else {
                float diameter = engine.tool == InkEngine.Tool.INK && erasing ? 12 : engine.brushSize();
                float radius = Math.max(4 * unit, diameter * paper.width() / (2 * bitmap.getWidth()));
                canvas.drawCircle(hoverX, hoverY, radius, cursor);
            }
        }
    }

    void refresh() {
        if (bitmap.getWidth() != engine.width() || bitmap.getHeight() != engine.height()) resize();
        dirty = true;
        postInvalidateOnAnimation();
    }

    boolean hasInput() {
        return pointer != MotionEvent.INVALID_POINTER_ID;
    }

    boolean finishInput() {
        pendingFill = false;
        pointer = MotionEvent.INVALID_POINTER_ID;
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
        pendingFill = false;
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
        if (event.getToolType(0) != MotionEvent.TOOL_TYPE_STYLUS
            && event.getToolType(0) != MotionEvent.TOOL_TYPE_ERASER) {
            return super.onHoverEvent(event);
        }
        if (hasInput()) return true;
        erasing = engine.eraser || event.getToolType(0) == MotionEvent.TOOL_TYPE_ERASER
            || event.isButtonPressed(MotionEvent.BUTTON_STYLUS_PRIMARY);
        cursor.setColor(erasing ? 0xffc83449 : 0xff086cad);
        hoverX = event.getX();
        hoverY = event.getY();
        hovering = event.getActionMasked() != MotionEvent.ACTION_HOVER_EXIT
            && pointer == MotionEvent.INVALID_POINTER_ID && paper.contains(hoverX, hoverY);
        invalidate();
        return true;
    }

    private void sample(float px, float py, float pressure) {
        if (leftPaper || pendingFill || pressure <= 0) return;
        // Clamping off-page motion would drag the eraser along the edge.
        if (!paper.contains(px, py)) {
            leftPaper = true;
            return;
        }
        float x = Math.max(0, Math.min(bitmap.getWidth() - 1,
            (px - paper.left) * bitmap.getWidth() / paper.width()));
        float y = Math.max(0, Math.min(bitmap.getHeight() - 1,
            (py - paper.top) * bitmap.getHeight() / paper.height()));
        if (drawing) {
            engine.push(x, y, pressure);
        } else {
            strokeRevision = engine.revision();
            if (engine.tool == InkEngine.Tool.FILL && !erasing) {
                // A palm cancellation must never leave a flood fill behind.
                pendingFill = true;
                seedX = (int) x;
                seedY = (int) y;
                return;
            }
            if (engine.tool != InkEngine.Tool.INK) {
                try {
                    engine.beginRaster(engine.paintLayer, x, y, pressure, erasing, engine.softness,
                        engine.paintOpacity, engine.alphaLock);
                } catch (IOException error) {
                    leftPaper = true;
                    Toast.makeText(getContext(), error.getMessage(), Toast.LENGTH_LONG).show();
                    return;
                }
            } else if (erasing) engine.beginErase(x, y);
            else engine.begin(x, y, pressure);
            drawing = true;
        }
        refresh();
    }

    @SuppressLint("ClickableViewAccessibility")
    @Override public boolean onTouchEvent(MotionEvent event) {
        int action = event.getActionMasked();
        int index = event.getActionIndex();
        if (action == MotionEvent.ACTION_CANCEL) {
            cancelInput();
            return true;
        }
        if (action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_POINTER_DOWN) {
            int tool = event.getToolType(index);
            if (tool == MotionEvent.TOOL_TYPE_MOUSE && !event.isButtonPressed(MotionEvent.BUTTON_PRIMARY)) {
                return true;
            }
            boolean stylus = tool == MotionEvent.TOOL_TYPE_STYLUS || tool == MotionEvent.TOOL_TYPE_ERASER;
            if (action == MotionEvent.ACTION_DOWN) cancelInput();
            if (!paper.contains(event.getX(index), event.getY(index))) return true;
            // A palm may arrive before the pen. It must not take over a pen stroke.
            if (pointer != MotionEvent.INVALID_POINTER_ID && (pen || !stylus)) return true;
            cancelInput();
            pen = stylus;
            leftPaper = false;
            // Releasing a barrel button mid-stroke must not switch back to ink.
            erasing = engine.eraser || tool == MotionEvent.TOOL_TYPE_ERASER
                || (stylus && event.isButtonPressed(MotionEvent.BUTTON_STYLUS_PRIMARY));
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

        for (int i = 0; i < event.getHistorySize(); i++) {
            sample(event.getHistoricalX(index, i), event.getHistoricalY(index, i),
                event.getHistoricalPressure(index, i));
        }
        sample(event.getX(index), event.getY(index), event.getPressure(index));
        if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_POINTER_UP) {
            if (pendingFill && paper.contains(event.getX(index), event.getY(index))) {
                try {
                    engine.fillRaster(engine.paintLayer, seedX, seedY, engine.paintOpacity, engine.alphaLock);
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
