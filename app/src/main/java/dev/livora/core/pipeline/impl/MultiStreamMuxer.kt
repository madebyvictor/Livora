package dev.livora.core.pipeline.impl

import dev.livora.core.pipeline.StreamDestination
import dev.livora.core.pipeline.StreamMuxer
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.withContext
import java.util.concurrent.CopyOnWriteArrayList

/**
 * Phase 5 Multistreaming fanout muxer.
 *
 * Implements [StreamMuxer] by holding a list of downstream target [StreamMuxer] instances
 * (e.g. YouTube RTMPS, Twitch RTMP, Custom SRT Server).
 *
 * Writes encoded video/audio frames concurrently to all registered endpoints,
 * allowing single-encode multi-destination broadcast with zero extra GPU/CPU encoding cost.
 */
class MultiStreamMuxer(
    private val targetMuxers: List<StreamMuxer> = emptyList()
) : StreamMuxer {

    private val muxers = CopyOnWriteArrayList<StreamMuxer>(targetMuxers)

    fun addMuxer(muxer: StreamMuxer) {
        muxers.addIfAbsent(muxer)
    }

    fun removeMuxer(muxer: StreamMuxer) {
        muxers.remove(muxer)
    }

    override val isConnected: Boolean
        get() = muxers.any { it.isConnected }

    override suspend fun connect(destination: StreamDestination): Unit = withContext(Dispatchers.IO) {
        muxers.map { muxer ->
            async {
                runCatching { muxer.connect(destination) }
            }
        }.awaitAll()
    }

    override suspend fun writeVideo(
        data: ByteArray,
        presentationTimeUs: Long,
        isKeyFrame: Boolean
    ): Unit = withContext(Dispatchers.IO) {
        muxers.map { muxer ->
            async {
                if (muxer.isConnected) {
                    runCatching { muxer.writeVideo(data, presentationTimeUs, isKeyFrame) }
                }
            }
        }.awaitAll()
    }

    override suspend fun writeAudio(
        data: ByteArray,
        presentationTimeUs: Long
    ): Unit = withContext(Dispatchers.IO) {
        muxers.map { muxer ->
            async {
                if (muxer.isConnected) {
                    runCatching { muxer.writeAudio(data, presentationTimeUs) }
                }
            }
        }.awaitAll()
    }

    override suspend fun disconnect(): Unit = withContext(Dispatchers.IO) {
        muxers.map { muxer ->
            async {
                runCatching { muxer.disconnect() }
            }
        }.awaitAll()
    }
}
