package app.crossdraw.inkpreview;

import java.io.IOException;
import java.nio.ByteBuffer;

final class InkEngine implements AutoCloseable {
    static {
        System.loadLibrary("crossdraw_android");
    }

    static final int WIDTH = 1024;
    static final int HEIGHT = 768;

    // Owned by JNI and retained across Activity configuration changes.
    private long handle;
    private long recovery;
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
    native void clearRecovery() throws IOException;

    native int brushColor();
    native float brushSize();
    native void setBrush(int rgb, float diameter) throws IOException;
    native void begin(float x, float y, float pressure);
    native void beginErase(float x, float y);
    native long revision();
    native void push(float x, float y, float pressure);
    native boolean end();
    native void cancel();
    native void undo();
    native void redo();
    native boolean canUndo();
    native boolean canRedo();
    native int layerCount();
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
    native byte[] svg() throws IOException;
    native byte[] encode() throws IOException;
    native void decode(byte[] bytes) throws IOException;
}
