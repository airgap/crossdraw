package com.crossdraw.app;

import static java.nio.file.StandardOpenOption.READ;
import static java.nio.file.StandardOpenOption.WRITE;
import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.channels.FileChannel;
import java.nio.channels.FileLock;
import java.nio.channels.OverlappingFileLockException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Random;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

public class ArtworkFilesTest {
    private static final byte[] PRIOR = {'C', 'D', 'R', 'W', 0, 1, 2, 3, (byte) 0xFF};
    private static final int[] CHUNKS = {1, 4095, 65536, 0, 65537, 70000, 7};

    @Rule
    public TemporaryFolder folder = new TemporaryFolder();

    private static void assertReserveFails(FileChannel channel, String message) {
        try {
            FileLock unexpected = ArtworkFiles.reserve(channel);
            fail("reserve() should have refused, but returned " + unexpected);
        } catch (IOException e) {
            assertEquals(message, e.getMessage());
        }
    }

    @Test
    public void rejectsNonemptyAliasWithoutChangingItAndReleasesItsLock() throws IOException {
        Path real = folder.newFile("artwork.bin").toPath();
        Files.write(real, PRIOR);
        Path alias = Files.createLink(real.resolveSibling("alias.bin"), real);
        assertNotEquals(real, alias);
        assertTrue(Files.isSameFile(real, alias));

        try (FileChannel channel = FileChannel.open(alias, READ, WRITE)) {
            assertReserveFails(channel, "Choose a new, empty file.");
            assertTrue(channel.isOpen());
            assertEquals(0, channel.position());
            assertEquals(PRIOR.length, channel.size());

            try (FileChannel other = FileChannel.open(real, WRITE);
                 FileLock again = other.tryLock()) {
                assertNotNull("reserve() must release its lock after refusing", again);
                assertTrue(again.isValid());
            }
        }
        assertArrayEquals(PRIOR, Files.readAllBytes(real));
    }

    @Test
    public void rejectsEmptyFilePositionedPastStartAndReleasesLock() throws IOException {
        Path file = folder.newFile("positioned.bin").toPath();
        try (FileChannel channel = FileChannel.open(file, READ, WRITE)) {
            channel.position(5);
            assertReserveFails(channel, "Choose a new, empty file.");
            try (FileChannel other = FileChannel.open(file, WRITE);
                 FileLock again = other.tryLock()) {
                assertNotNull(again);
            }
        }
        assertEquals(0, Files.size(file));
    }

    @Test
    public void reportsHeldCompetingLockAsInUseThenSucceedsOnceReleased() throws IOException {
        Path file = folder.newFile("busy.bin").toPath();
        try (FileChannel holder = FileChannel.open(file, WRITE);
             FileLock held = holder.lock();
             FileChannel contender = FileChannel.open(file, WRITE)) {
            try {
                FileLock unexpected = ArtworkFiles.reserve(contender);
                fail("reserve() should have refused a locked file, but returned " + unexpected);
            } catch (IOException e) {
                assertEquals("Destination already in use.", e.getMessage());
                assertTrue(e.getCause() instanceof OverlappingFileLockException);
            }
            assertTrue("competing lock must stay held", held.isValid());
            assertTrue(contender.isOpen());

            held.release();
            assertFalse(held.isValid());
            try (FileLock mine = ArtworkFiles.reserve(contender)) {
                assertTrue(mine.isValid());
                assertFalse(mine.isShared());
            }
        }
        assertEquals(0, Files.size(file));
    }

    @Test
    public void reservedStreamWritesMultipleChunksByteExactly() throws IOException {
        int total = 0;
        for (int size : CHUNKS) total += size;
        byte[] expected = new byte[total];
        new Random(0x5EED_C0DEL).nextBytes(expected);

        File file = folder.newFile("copy.bin");
        try (FileOutputStream stream = new FileOutputStream(file)) {
            FileChannel channel = stream.getChannel();
            FileLock lock = ArtworkFiles.reserve(channel);
            try {
                assertTrue(lock.isValid());
                assertFalse(lock.isShared());
                assertEquals(0, lock.position());
                assertEquals(Long.MAX_VALUE, lock.size());

                int offset = 0;
                for (int size : CHUNKS) {
                    stream.write(expected, offset, size);
                    offset += size;
                    assertEquals(offset, channel.position());
                }
                assertEquals(total, channel.size());
                channel.force(true);
                assertTrue(lock.isValid());
            } finally {
                lock.release();
            }
        }

        byte[] actual = Files.readAllBytes(file.toPath());
        assertEquals(expected.length, actual.length);
        assertArrayEquals(expected, actual);
    }
}
