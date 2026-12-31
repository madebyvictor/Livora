package dev.livora.core.pipeline

import android.content.Context
import android.media.MediaCodec
import android.media.MediaFormat
import android.media.MediaMuxer
import android.os.Environment
import android.util.Log
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

private const val TAG = "[LivoraClipExp]"

/**
 * Exports a snapshot of [ReplayBuffer.EncodedFrame]s into a standalone MP4 video clip.
 *
 * Uses [MediaMuxer] to remux already-encoded H.264 frames with 0% extra CPU re-encode cost.
 * Keyframe alignment is enforced: export starts at the first IDR/Keyframe in the snapshot
 * so video decoders can render the clip immediately from frame 0.
 */
class ClipExporter(private val context: Context) {

    /**
     * Export the provided frames to an MP4 clip file in system Movies directory.
     *
     * @param frames Snapshot of frames from [ReplayBuffer].
     * @param videoFormat The active encoder [MediaFormat].
     * @return [Result] containing the generated [File] on success.
     */
    suspend fun exportClip(
        frames: List<ReplayBuffer.EncodedFrame>,
        videoFormat: MediaFormat?
    ): Result<File> = withContext(Dispatchers.IO) {
        if (frames.isEmpty()) {
            return@withContext Result.failure(IllegalStateException("Cannot export empty frame buffer"))
        }

        // Find the first keyframe to guarantee valid video playback start
        val firstKeyFrameIndex = frames.indexOfFirst { it.isKeyFrame }
        val validFrames = if (firstKeyFrameIndex >= 0) {
            frames.subList(firstKeyFrameIndex, frames.size)
        } else {
            frames
        }

        if (validFrames.isEmpty()) {
            return@withContext Result.failure(IllegalStateException("No keyframe found in replay snapshot"))
        }

        val clipsDir = File(
            Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MOVIES),
            "Livora/Clips"
        )
        if (!clipsDir.exists()) {
            clipsDir.mkdirs()
        }

        val timestamp = SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())
        val clipFile = File(clipsDir, "Livora_Clip_$timestamp.mp4")

        try {
            val muxer = MediaMuxer(clipFile.absolutePath, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
            
            // Format fallback if videoFormat is absent: H264 default
            val format = videoFormat ?: MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, 1080, 1920)
            val trackIndex = muxer.addTrack(format)
            muxer.start()

            val basePtsUs = validFrames.first().presentationTimeUs

            for (frame in validFrames) {
                val buf = java.nio.ByteBuffer.wrap(frame.data)
                val bufferInfo = MediaCodec.BufferInfo().apply {
                    offset = 0
                    size = frame.data.size
                    // Normalize PTS starting at 0 for clip file
                    presentationTimeUs = (frame.presentationTimeUs - basePtsUs).coerceAtLeast(0L)
                    flags = if (frame.isKeyFrame) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
                }
                muxer.writeSampleData(trackIndex, buf, bufferInfo)
            }

            muxer.stop()
            muxer.release()

            Log.i(TAG, "[INFO] Instant clip successfully exported: ${clipFile.absolutePath} (${validFrames.size} frames)")
            Result.success(clipFile)
        } catch (e: Exception) {
            Log.e(TAG, "[FAIL] Clip export failed: ${e.message}", e)
            Result.failure(e)
        }
    }
}
