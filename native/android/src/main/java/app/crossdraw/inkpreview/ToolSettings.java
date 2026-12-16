package app.crossdraw.inkpreview;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.zip.CRC32;

final class ToolSettings {
    // Uppercase denotes Shift. The three positions are Undo, Redo and alternate Redo.
    static final String DEFAULT_KEYS = "zZy";
    static final int MAX_NAME = 48;
    static final int MAX_PRESETS = 64;
    private static final int ORIGINAL_VERSION = 2;
    private static final int FILL_VERSION = 3;
    private final File file;
    private ArrayList<Preset> brushes = new ArrayList<>();
    private String keys = DEFAULT_KEYS;
    private Viewport viewport = new Viewport("", false, 1, .5f, .5f);

    static final class Viewport {
        final String document;
        final boolean layers;
        final float zoom, x, y;

        Viewport(String document, boolean layers, float zoom, float x, float y) {
            this.document = document;
            this.layers = layers;
            this.zoom = zoom;
            this.x = x;
            this.y = y;
        }

        boolean valid() {
            return zoom >= 1 && zoom <= 16 && x >= 0 && x <= 1 && y >= 0 && y <= 1;
        }
    }

    static final class Preset {
        final String name;
        final InkEngine.Tool tool;
        final int rgb, diameter, softness, opacity;
        final boolean alphaLock;
        final InkEngine.Dynamics dynamics;
        final InkEngine.Mixer mixer;
        final InkEngine.Fill fill;

        Preset(String name, InkEngine.Tool tool, int rgb, int diameter, int softness, int opacity,
               boolean alphaLock, InkEngine.Dynamics dynamics, InkEngine.Mixer mixer,
               InkEngine.Fill fill) throws IOException {
            this.name = name.trim();
            if (!validName(this.name) || rgb < 0 || rgb > 0xffffff || diameter < 1 || diameter > 64
                    || softness < 0 || softness > 100 || opacity < 0 || opacity > 100) {
                throw new IOException("Invalid brush preset");
            }
            this.tool = tool;
            this.rgb = rgb;
            this.diameter = diameter;
            this.softness = softness;
            this.opacity = opacity;
            this.alphaLock = alphaLock;
            if ((tool == InkEngine.Tool.TEXTURE) != (dynamics != null)) throw new IOException("Invalid brush dynamics");
            if ((tool == InkEngine.Tool.MIXER) != (mixer != null)) throw new IOException("Invalid mixer brush");
            this.dynamics = dynamics;
            this.mixer = mixer;
            if (tool.isFill() != (fill != null)) throw new IOException("Invalid fill preset");
            this.fill = fill;
        }
    }

    private static InkEngine.Dynamics readDynamics(DataInputStream input) throws IOException {
        try {
            return new InkEngine.Dynamics(InkEngine.Texture.valueOf(input.readUTF()),
                InkEngine.Calibration.valueOf(input.readUTF()), input.readUnsignedByte(), input.readUnsignedByte(),
                input.readUnsignedByte(), input.readUnsignedShort(), input.readUnsignedByte());
        } catch (IllegalArgumentException error) {
            throw new IOException("Invalid brush dynamics", error);
        }
    }

    private static InkEngine.Mixer readMixer(DataInputStream input) throws IOException {
        try {
            return new InkEngine.Mixer(input.readUnsignedByte(), input.readUnsignedByte(), input.readUnsignedByte(),
                input.readUnsignedByte(), input.readUnsignedByte(), input.readUnsignedByte());
        } catch (IllegalArgumentException error) {
            throw new IOException("Invalid mixer brush", error);
        }
    }

    private static InkEngine.Fill readFill(DataInputStream input, int version) throws IOException {
        if (version == ORIGINAL_VERSION) return InkEngine.Fill.DEFAULT;
        try {
            return new InkEngine.Fill(input.readUnsignedByte(), input.readUnsignedByte(), input.readUnsignedByte());
        } catch (IllegalArgumentException error) {
            throw new IOException("Invalid fill settings", error);
        }
    }

    static boolean validName(String name) {
        return name.length() <= MAX_NAME && !name.codePoints().anyMatch(Character::isISOControl)
            && name.codePoints().anyMatch(c -> !Character.isWhitespace(c) && !Character.isSpaceChar(c));
    }

    static boolean allowed(char key) {
        if (key > 127) return false;
        char letter = Character.toLowerCase(key);
        return letter >= 'a' && letter <= 'z' && "acosvx".indexOf(letter) < 0;
    }

    static boolean validKeys(String value) {
        return value.length() == 3 && value.chars().distinct().count() == 3
            && value.chars().allMatch(c -> allowed((char) c));
    }

    ToolSettings(File directory) throws IOException {
        file = new File(directory, "tools.bin");
        if (!file.exists()) return;
        if (file.length() > 65536) throw new IOException("Tool settings are too large");
        byte[] bytes = Files.readAllBytes(file.toPath());
        if (bytes.length < 4) throw new IOException("Truncated tool settings");
        CRC32 crc = new CRC32();
        crc.update(bytes, 0, bytes.length - 4);
        try (DataInputStream input = new DataInputStream(new ByteArrayInputStream(bytes))) {
            int version = input.readInt();
            if (version != ORIGINAL_VERSION && version != FILL_VERSION) throw new IOException("Unsupported tool settings");
            viewport = new Viewport(input.readUTF(), input.readBoolean(), input.readFloat(),
                input.readFloat(), input.readFloat());
            if (!viewport.valid()) throw new IOException("Invalid saved viewport");
            keys = input.readUTF();
            if (!validKeys(keys)) throw new IOException("Invalid shortcuts");
            int count = input.readUnsignedByte();
            if (count > MAX_PRESETS) throw new IOException("Too many brushes");
            for (int i = 0; i < count; i++) {
                String name = input.readUTF();
                InkEngine.Tool tool;
                try {
                    tool = InkEngine.Tool.valueOf(input.readUTF());
                } catch (IllegalArgumentException invalid) {
                    throw new IOException("Unknown brush tool", invalid);
                }
                Preset brush = new Preset(name, tool, input.readInt(), input.readUnsignedByte(),
                    input.readUnsignedByte(), input.readUnsignedByte(), input.readBoolean(),
                    tool == InkEngine.Tool.TEXTURE ? readDynamics(input) : null,
                    tool == InkEngine.Tool.MIXER ? readMixer(input) : null,
                    tool.isFill() ? readFill(input, version) : null);
                if (duplicate(brush.name, -1)) throw new IOException("Duplicate brush");
                brushes.add(brush);
            }
            if (input.readInt() != (int) crc.getValue() || input.read() != -1) {
                throw new IOException("Corrupt tool settings");
            }
        }
    }

    static ToolSettings reset(File directory) throws IOException {
        File corrupt = new File(directory, "tools.bin");
        if (!corrupt.isFile()) throw new IOException("Cannot archive tool settings");
        File backup = File.createTempFile("tools-recovery-", ".bin", directory);
        Files.move(corrupt.toPath(), backup.toPath(), StandardCopyOption.ATOMIC_MOVE,
            StandardCopyOption.REPLACE_EXISTING);
        return new ToolSettings(directory);
    }

    int size() { return brushes.size(); }
    Preset preset(int index) { return brushes.get(index); }
    String keys() { return keys; }
    Viewport viewport() { return viewport; }

    boolean setViewport(Viewport next) throws IOException {
        if (!next.valid()) throw new IOException("Invalid viewport");
        if (viewport.document.equals(next.document) && viewport.layers == next.layers
            && viewport.zoom == next.zoom && viewport.x == next.x && viewport.y == next.y) return false;
        save(brushes, keys, next);
        return true;
    }

    boolean duplicate(String name, int except) {
        for (int i = 0; i < size(); i++) {
            if (i != except && preset(i).name.equalsIgnoreCase(name)) return true;
        }
        return false;
    }

    void put(int index, Preset value) throws IOException {
        if (duplicate(value.name, index)) throw new IOException("Duplicate name");
        ArrayList<Preset> next = new ArrayList<>(brushes);
        if (index == -1) next.add(value);
        else next.set(index, value);
        if (next.size() > MAX_PRESETS) throw new IOException("Too many brushes");
        save(next, keys, viewport);
    }

    void delete(int index) throws IOException {
        ArrayList<Preset> next = new ArrayList<>(brushes);
        next.remove(index);
        save(next, keys, viewport);
    }

    void setKeys(String value) throws IOException {
        if (!validKeys(value)) throw new IOException("Invalid shortcuts");
        save(brushes, value, viewport);
    }

    private void save(ArrayList<Preset> next, String shortcuts, Viewport view) throws IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        try (DataOutputStream out = new DataOutputStream(bytes)) {
            // Keep prior readers working whenever every fill can be represented exactly by version 2.
            boolean extended = next.stream().anyMatch(p -> p.fill != null && !p.fill.equals(InkEngine.Fill.DEFAULT));
            out.writeInt(extended ? FILL_VERSION : ORIGINAL_VERSION);
            out.writeUTF(view.document);
            out.writeBoolean(view.layers);
            out.writeFloat(view.zoom);
            out.writeFloat(view.x);
            out.writeFloat(view.y);
            out.writeUTF(shortcuts);
            out.writeByte(next.size());
            for (Preset brush : next) {
                out.writeUTF(brush.name);
                out.writeUTF(brush.tool.name());
                out.writeInt(brush.rgb);
                out.writeByte(brush.diameter);
                out.writeByte(brush.softness);
                out.writeByte(brush.opacity);
                out.writeBoolean(brush.alphaLock);
                // Tool-specific fields preserve the byte layout of existing presets.
                if (brush.tool == InkEngine.Tool.TEXTURE) {
                    InkEngine.Dynamics d = brush.dynamics;
                    out.writeUTF(d.texture().name());
                    out.writeUTF(d.calibration().name());
                    out.writeByte(d.spacing());
                    out.writeByte(d.smoothing());
                    out.writeByte(d.tilt());
                    out.writeShort(d.scale());
                    out.writeByte(d.depth());
                } else if (brush.tool == InkEngine.Tool.MIXER) {
                    InkEngine.Mixer m = brush.mixer;
                    out.writeByte(m.wet());
                    out.writeByte(m.load());
                    out.writeByte(m.mix());
                    out.writeByte(m.flow());
                    out.writeByte(m.hardness());
                    out.writeByte(m.spacing());
                } else if (extended && brush.fill != null) {
                    out.writeByte(brush.fill.tolerance());
                    out.writeByte(brush.fill.gap());
                    out.writeByte(brush.fill.expand());
                }
            }
            CRC32 crc = new CRC32();
            crc.update(bytes.toByteArray());
            out.writeInt((int) crc.getValue());
        }
        // Publish neither the new bindings nor the brush list until replacement succeeds.
        File staged = new File(file.getParentFile(), "tools.tmp");
        try (FileOutputStream output = new FileOutputStream(staged)) {
            bytes.writeTo(output);
            output.getFD().sync();
        }
        Files.move(staged.toPath(), file.toPath(), StandardCopyOption.ATOMIC_MOVE,
            StandardCopyOption.REPLACE_EXISTING);
        brushes = next;
        keys = shortcuts;
        viewport = view;
    }
}
