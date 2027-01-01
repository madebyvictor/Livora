package dev.livora.core.pipeline

import android.content.ContentValues
import android.content.Context
import android.media.MediaCodec
import android.media.MediaFormat
import android.media.MediaMuxer
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.provider.MediaStore
import android.util.Log
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.nio.ByteBuffer
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

private const val TAG = "[LivoraClipExp]"

/**
 * Exports a snapshot of [ReplayBuffer.EncodedFrame]s into a standalone MP4 video clip
 * with 0% CPU re-encoding. Supports Android 10-15 Scoped Storage via MediaStore.
 */
class ClipExporter(private val context: Context) {

    suspend fun exportClip(
        frames: List<ReplayBuffer.EncodedFrame>,
        videoFormat: MediaFormat?
    ): Result<File> = withContext(Dispatchers.IO) {
        if (frames.isEmpty()) {
            return@withContext Result.failure(IllegalStateException("Cannot export empty frame buffer"))
        }
        val format = videoFormat
            ?: return@withContext Result.failure(IllegalStateException("Encoder output format not ready yet"))

        val firstKeyFrameIndex = frames.indexOfFirst { it.isKeyFrame }
        if (firstKeyFrameIndex < 0) {
            return@withContext Result.failure(IllegalStateException("No keyframe found in replay snapshot"))
        }
        val validFrames = frames.subList(firstKeyFrameIndex, frames.size)
        val timestamp = SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())
        val fileName = "Livora_Clip_$timestamp.mp4"

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            exportViaMediaStore(validFrames, format, fileName)
        } else {
            exportLegacyFile(validFrames, format, fileName)
        }
    }

    private fun exportViaMediaStore(
        validFrames: List<ReplayBuffer.EncodedFrame>,
        format: MediaFormat,
        fileName: String
    ): Result<File> {
        val resolver = context.contentResolver
        val values = ContentValues().apply {
            put(MediaStore.Video.Media.DISPLAY_NAME, fileName)
            put(MediaStore.Video.Media.MIME_TYPE, "video/mp4")
            put(MediaStore.Video.Media.RELATIVE_PATH, "${Environment.DIRECTORY_MOVIES}/Livora/Clips")
            put(MediaStore.Video.Media.IS_PENDING, 1)
        }
        val uri: Uri = resolver.insert(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, values)
            ?: return Result.failure(IllegalStateException("Failed to create MediaStore entry"))

        var pfd: ParcelFileDescriptor? = null
        var muxer: MediaMuxer? = null
        var started = false
        var failed = false
        return try {
            pfd = resolver.openFileDescriptor(uri, "rw")
                ?: throw IllegalStateException("Failed to open clip descriptor")
            muxer = MediaMuxer(pfd.fileDescriptor, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
            writeSamples(muxer, format, validFrames) { started = true }
            if (started) {
                muxer.stop()
                started = false
            }

            val doneValues = ContentValues().apply { put(MediaStore.Video.Media.IS_PENDING, 0) }
            resolver.update(uri, doneValues, null, null)

            Log.i(TAG, "[INFO] Instant clip saved via MediaStore: $fileName (${validFrames.size} frames)")
            Result.success(File(fileName))
        } catch (e: Exception) {
            failed = true
            runCatching { resolver.delete(uri, null, null) }
            Log.e(TAG, "[FAIL] Clip export failed: ${e.message}", e)
            Result.failure(e)
        } finally {
            if (started) {
                val stopOk = runCatching { muxer?.stop() }.isSuccess
                if (!stopOk && !failed) runCatching { resolver.delete(uri, null, null) }
            }
            runCatching { muxer?.release() }
            runCatching { pfd?.close() }
        }
    }

    @Suppress("DEPRECATION")
    private fun exportLegacyFile(
        validFrames: List<ReplayBuffer.EncodedFrame>,
        format: MediaFormat,
        fileName: String
    ): Result<File> {
        val clipsDir = File(
            Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MOVIES),
            "Livora/Clips"
        )
        if (!clipsDir.exists()) clipsDir.mkdirs()
        val clipFile = File(clipsDir, fileName)
        var muxer: MediaMuxer? = null
        var started = false
        return try {
            muxer = MediaMuxer(clipFile.absolutePath, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
            writeSamples(muxer, format, validFrames) { started = true }
            Log.i(TAG, "[INFO] Instant clip exported: ${clipFile.absolutePath} (${validFrames.size} frames)")
            Result.success(clipFile)
        } catch (e: Exception) {
            runCatching { clipFile.delete() }
            Log.e(TAG, "[FAIL] Clip export failed: ${e.message}", e)
            Result.failure(e)
        } finally {
            if (started) runCatching { muxer?.stop() }
            runCatching { muxer?.release() }
        }
    }

    private fun writeSamples(
        muxer: MediaMuxer,
        format: MediaFormat,
        validFrames: List<ReplayBuffer.EncodedFrame>,
        onStarted: () -> Unit
    ) {
        val trackIndex = muxer.addTrack(format)
        muxer.start()
        onStarted()
        val basePtsUs = validFrames.first().presentationTimeUs
        val info = MediaCodec.BufferInfo()
        for (frame in validFrames) {
            val buf = ByteBuffer.wrap(frame.data)
            info.set(
                0,
                frame.data.size,
                (frame.presentationTimeUs - basePtsUs).coerceAtLeast(0L),
                if (frame.isKeyFrame) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
            )
            muxer.writeSampleData(trackIndex, buf, info)
        }
    }
}
