package app.crossdraw.inkpreview;

import java.io.IOException;
import java.nio.ByteBuffer;

final class InkEngine implements AutoCloseable {
    static {
        System.loadLibrary("crossdraw_android");
    }

    static native String[] textLayers(byte[] source) throws IOException;
    static native byte[] editLettering(byte[] source, String board, String layer, String text) throws IOException;

    static native String[] curveLayers(byte[] source) throws IOException;
    private static native void openCurve(LayerEdit owner, byte[] source, int index) throws IOException;
    static native String[] linkedLayers(byte[] source) throws IOException;
    private static native void openLinked(LayerEdit owner, byte[] source, int index, String expected) throws IOException;
    static native String[] imageLayers(byte[] source) throws IOException;
    private static native void openImage(LayerEdit owner, byte[] source, String layer) throws IOException;
    static native String[] maskLayers(byte[] source) throws IOException;
    static native String[] visibilityLayers(byte[] source) throws IOException;
    private static native void openLayer(LayerEdit owner, byte[] source, int index) throws IOException;
    private static native void openMask(LayerEdit owner, byte[] source, String board, String layer) throws IOException;

    static final class LayerEdit implements AutoCloseable {
        private long handle;

        LayerEdit(byte[] source, int index) throws IOException {
            openLayer(this, source, index);
        }

        LayerEdit(byte[] source, String board, String layer) throws IOException {
            openMask(this, source, board, layer);
        }

        LayerEdit(byte[] source, String layer) throws IOException {
            openImage(this, source, layer);
        }

        LayerEdit(byte[] source, int index, String expected) throws IOException {
            openLinked(this, source, index, expected);
        }

        LayerEdit(int segment, byte[] source) throws IOException {
            openCurve(this, source, segment);
        }

        native double[] curvePoints() throws IOException;
        native void curveMove(int point, double x, double y) throws IOException;
        native double[] snapLines(boolean guides) throws IOException;
        native double[] curveSnap(double x, double y, int flags, double zoom, double threshold, double gridSize) throws IOException;
        native byte[] panelCopy() throws IOException;
        native byte[] splitCurve() throws IOException;
        native byte[] imageRgba() throws IOException;
        native boolean replacePng(byte[] png) throws IOException;
        native boolean enabled() throws IOException;
        native boolean modified() throws IOException;
        native boolean canUndo() throws IOException;
        native boolean canRedo() throws IOException;
        native void select(int row) throws IOException;
        native int step(boolean redo) throws IOException;
        native void setEnabled(boolean enabled) throws IOException;
        native double[] position() throws IOException;
        native boolean canTranslate() throws IOException;
        native boolean translate(int dx, int dy) throws IOException;
        native int blendMode() throws IOException;
        native void setBlendMode(int mode) throws IOException;
        native double opacity() throws IOException;
        native void setOpacity(double opacity) throws IOException;
        native byte[] save() throws IOException;
        private native void release();

        @Override public void close() {
            if (handle != 0) release();
        }
    }

    static final int WIDTH = 1024;
    static final int HEIGHT = 768;

    // Owned by JNI and retained across Activity configuration changes.
    private long handle;
    private long recovery;
    enum Tool {
        INK, PAINT, FILL, FILL_VISIBLE, SMUDGE, TEXTURE, MIXER, WEB_SMUDGE;

        boolean isSmudge() { return this == SMUDGE || this == WEB_SMUDGE; }
        boolean isFill() { return this == FILL || this == FILL_VISIBLE; }
    }
    enum Texture { CANVAS, NOISE, BURLAP, BRICK, CROSSHATCH, NONE }
    enum Calibration { LINEAR, LIGHT, HEAVY }

    record Dynamics(Texture texture, Calibration calibration, int spacing, int smoothing, int tilt,
                    int scale, int depth) {
        static final Dynamics DEFAULT = new Dynamics(Texture.CANVAS, Calibration.LINEAR, 20, 20, 50, 100, 80);

        Dynamics {
            if (spacing < 1 || spacing > 200 || smoothing < 0 || smoothing > 90 || tilt < 0 || tilt > 100
                    || scale < 10 || scale > 1000 || depth < 0 || depth > 100) {
                throw new IllegalArgumentException("Brush setting outside the supported range");
            }
        }

        String json() {
            String pattern = texture == Texture.NONE ? "null" : "\"" + texture.name().toLowerCase(java.util.Locale.ROOT) + "\"";
            return "{\"texture\":" + pattern + ",\"calibration\":\"" + calibration.name().toLowerCase(java.util.Locale.ROOT)
                + "\",\"spacing\":" + spacing / 100f + ",\"smoothing\":" + smoothing + ",\"tiltBoost\":" + tilt
                + ",\"textureScale\":" + scale + ",\"textureDepth\":" + depth + "}";
        }
    }

    record Fill(int tolerance, int gap, int expand) {
        static final int[] LEVELS = {0, 24, 64};
        static final int[] PIXELS = {0, 1, 2, 4};
        static final Fill DEFAULT = new Fill(0, 0, 0);

        Fill {
            if (java.util.Arrays.binarySearch(LEVELS, tolerance) < 0
                    || java.util.Arrays.binarySearch(PIXELS, gap) < 0
                    || java.util.Arrays.binarySearch(PIXELS, expand) < 0) {
                throw new IllegalArgumentException("Invalid fill settings");
            }
        }
    }

    record Mixer(int wet, int load, int mix, int flow, int hardness, int spacing) {
        static final Mixer DEFAULT = new Mixer(50, 50, 50, 50, 50, 25);

        Mixer {
            if (wet < 0 || wet > 100 || load < 0 || load > 100 || mix < 0 || mix > 100
                    || flow < 0 || flow > 100 || hardness < 0 || hardness > 100 || spacing < 1 || spacing > 200) {
                throw new IllegalArgumentException("Invalid mixer brush settings");
            }
        }

        String json() {
            return "{\"wet\":" + wet + ",\"load\":" + load + ",\"mix\":" + mix + ",\"flow\":" + flow
                + ",\"hardness\":" + hardness / 100.0 + ",\"spacing\":" + spacing / 100.0 + "}";
        }
    }

    Mixer mixer = Mixer.DEFAULT;
    boolean mixerAlphaLock;
    Dynamics dynamics = Dynamics.DEFAULT;
    enum Transform { FLIP_HORIZONTAL, FLIP_VERTICAL, ROTATE_CLOCKWISE, ROTATE_COUNTERCLOCKWISE }
    enum Shape { LINE, RECTANGLE, ELLIPSE }
    Shape shape;
    Tool tool = Tool.INK;
    int paintLayer = -1;
    float softness;
    float paintOpacity = 1;
    boolean alphaLock;
    record Smudge(float strength, float softness, boolean alphaLock) {}
    Smudge pressureSmudge = new Smudge(1, 0, false);
    Smudge webSmudge = new Smudge(.6f, .5f, false);
    Smudge smudge() { return tool == Tool.WEB_SMUDGE ? webSmudge : pressureSmudge; }
    Fill fill = Fill.DEFAULT;
    // Live vector ink smoothing lasts for this session only; it is never saved to presets or projects.
    int inkSmoothing;
    boolean eraser;
    boolean modified;
    boolean loadFailed;

    InkEngine() {
        create(WIDTH, HEIGHT);
    }

    private native void create(int width, int height);
    public native void close();

    native boolean openRecovery(String directory) throws IOException;
    native void checkpoint() throws IOException;
    native void closeRecovery();
    native void clearRecovery() throws IOException;

    native int brushColor();
    native float brushSize();
    native void setBrush(int rgb, float diameter) throws IOException;
    // Smoothing is 0 to 90 percent; 0 keeps the original unsmoothed ink.
    native void begin(float x, float y, float pressure, int smoothing);
    native void beginErase(float x, float y);
    native long revision();
    native void push(float x, float y, float pressure);
    native boolean end();
    native void cancel();
    native void undo();
    native void redo();
    native boolean canUndo();
    native boolean canRedo();
    native String documentId();
    native int width();
    native int height();
    native int layerCount();
    native float[] layerPoints(int index) throws IOException;
    native void movePointXY(int index, int point, float x, float y) throws IOException;
    native void movePoint(int index, int point, float x, float y, float pressure) throws IOException;
    native void insertPoint(int index, int before, float x, float y, float pressure) throws IOException;
    native void deletePoint(int index, int point) throws IOException;
    native boolean isRaster(int index);
    native void addShape(int kind, float x0, float y0, float x1, float y1) throws IOException;
    native void addBezier(float x0, float y0, float x1, float y1, float x2, float y2,
                          float x3, float y3) throws IOException;
    native void renameLayer(int index, String name) throws IOException;
    native int duplicateLayer(int index) throws IOException;
    native void moveRegion(int index, int x, int y, int width, int height, int dx, int dy) throws IOException;
    native void clearRegion(int index, int x, int y, int width, int height) throws IOException;
    native void transformRegion(int index, int x, int y, int width, int height, int op) throws IOException;
    native int duplicateRegion(int index, int x, int y, int width, int height) throws IOException;
    native void copyLasso(int layer, float[] xy, boolean cut, boolean alphaLock) throws IOException;
    native void moveLasso(int layer, float[] xy, int dx, int dy, boolean alphaLock) throws IOException;
    native int pasteLasso(String name) throws IOException;
    native boolean hasLasso();
    native int pastePng(byte[] bytes) throws IOException;
    native int adjustmentCount(int index);
    native void addAdjustment(int index, int kind, int value, int contrast) throws IOException;
    native void clearAdjustments(int index) throws IOException;
    native int frameCount();
    native boolean frameLooping() throws IOException;
    native int currentFrame();
    native String activeCel();
    native boolean hasRaster();
    native int frameSource(int index) throws IOException;
    native void selectFrame(int index) throws IOException;
    native int copyFrame(int index) throws IOException;
    native int captureFrame(int durationMs) throws IOException;
    native double frameDuration(int index) throws IOException;
    native void setFrameDuration(int index, int durationMs) throws IOException;
    native void recaptureFrame(int index) throws IOException;
    native void moveFrame(int from, int to) throws IOException;
    native void deleteFrame(int index) throws IOException;
    native void checkAnimatedGif() throws IOException;
    native void checkAnimatedPng() throws IOException;
    native void clearFrames() throws IOException;
    native void framePixels(int index, ByteBuffer rgba) throws IOException;
    native int newRaster() throws IOException;
    native float layerOpacity(int index);
    native int layerBlend(int index);
    native void setLayerStyle(int index, float opacity, int blend) throws IOException;
    native void beginRaster(int index, float x, float y, float pressure, boolean erase, float softness,
                            float opacity, boolean alphaLock) throws IOException;
    native void beginTexture(int index, float x, float y, float pressure, float tiltX, float tiltY,
                            float softness, float opacity, boolean alphaLock, String dynamics) throws IOException;
    native void pushPen(float x, float y, float pressure, float tiltX, float tiltY);
    native void beginMixer(int index, float x, float y, boolean alphaLock, String settings) throws IOException;
    native void beginWebSmudge(int index, float x, float y, float softness, float strength, boolean alphaLock, double spacing)
        throws IOException;
    native void beginSmudge(int index, float x, float y, float pressure, float softness,
                            float strength, boolean alphaLock) throws IOException;
    native void fillRaster(int index, int x, int y, float opacity, boolean alphaLock) throws IOException;
    native void fillVisible(int index, int x, int y, float opacity, boolean alphaLock) throws IOException;
    native void fillWithin(int index, int x, int y, int tolerance, int gap, int expand, boolean visible,
                           float opacity, boolean alphaLock) throws IOException;
    native String layerId(int index);
    native int layerIndex(String id);
    native String layerName(int index);
    native int layerRgb(int index);
    native boolean layerVisible(int index);
    native void toggleLayer(int index) throws IOException;
    native void moveLayer(int from, int to) throws IOException;
    native void deleteLayer(int index) throws IOException;
    native void render(ByteBuffer rgba);
    native byte[] png() throws IOException;
    native byte[] exportImage(String format) throws IOException;
    native byte[] svg() throws IOException;
    native byte[] encode() throws IOException;
    native void decode(byte[] bytes) throws IOException;
}
