package dev.livora.core.pipeline.impl

import android.graphics.SurfaceTexture
import android.opengl.GLES11Ext
import android.opengl.GLES20
import android.opengl.Matrix
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.FloatBuffer

/**
 * Renders an OES (external) texture to the current GL surface using a full-screen quad.
 *
 * OES textures are what Android gives you when you attach a SurfaceTexture to a
 * GL_TEXTURE_EXTERNAL_OES target — which is exactly what MediaProjection's
 * VirtualDisplay writes into. This renderer blits that texture to the encoder surface.
 *
 * Usage:
 *   1. Call [setup] after GL context is current.
 *   2. Feed frames via [draw] on each frame tick.
 *   3. Call [release] when session ends.
 */
class ScreenTextureRenderer {

    private var shader: GlShader? = null
    private var textureId = 0
    private var surfaceTexture: SurfaceTexture? = null

    private val transformMatrix = FloatArray(16)
    private var positionHandle = 0
    private var texCoordHandle = 0
    private var mvpMatrixHandle = 0
    private var texMatrixHandle = 0
    private var texSamplerHandle = 0

    private val mvpMatrix = FloatArray(16).also { Matrix.setIdentityM(it, 0) }

    companion object {
        private val VERTEX_DATA = floatArrayOf(
            // X, Y, Z      U, V
            -1f, -1f, 0f,   0f, 0f,
             1f, -1f, 0f,   1f, 0f,
            -1f,  1f, 0f,   0f, 1f,
             1f,  1f, 0f,   1f, 1f,
        )
        private const val COORDS_PER_VERTEX = 3
        private const val COORDS_PER_TEXCOORD = 2
        private const val STRIDE = (COORDS_PER_VERTEX + COORDS_PER_TEXCOORD) * 4

        private const val VERTEX_SHADER = """
            uniform mat4 uMVPMatrix;
            uniform mat4 uTexMatrix;
            attribute vec4 aPosition;
            attribute vec4 aTexCoord;
            varying vec2 vTexCoord;
            void main() {
                gl_Position = uMVPMatrix * aPosition;
                vTexCoord = (uTexMatrix * aTexCoord).xy;
            }
        """

        private const val FRAGMENT_SHADER = """
            #extension GL_OES_EGL_image_external : require
            precision mediump float;
            varying vec2 vTexCoord;
            uniform samplerExternalOES uTexSampler;
            void main() {
                gl_FragColor = texture2D(uTexSampler, vTexCoord);
            }
        """
    }

    private lateinit var vertexBuffer: FloatBuffer

    /**
     * Initialize shaders and create the OES texture.
     * Must be called on the GL thread with a current context.
     *
     * @return The [SurfaceTexture] the compositor must bind the VirtualDisplay to.
     */
    fun setup(frameWidth: Int, frameHeight: Int): SurfaceTexture {
        vertexBuffer = ByteBuffer
            .allocateDirect(VERTEX_DATA.size * 4)
            .order(ByteOrder.nativeOrder())
            .asFloatBuffer()
            .apply {
                put(VERTEX_DATA)
                position(0)
            }

        shader = GlShader(VERTEX_SHADER.trimIndent(), FRAGMENT_SHADER.trimIndent())
        shader!!.use()
        positionHandle = shader!!.attrib("aPosition")
        texCoordHandle = shader!!.attrib("aTexCoord")
        mvpMatrixHandle = shader!!.uniform("uMVPMatrix")
        texMatrixHandle = shader!!.uniform("uTexMatrix")
        texSamplerHandle = shader!!.uniform("uTexSampler")

        // Create the OES texture
        val texIds = IntArray(1)
        GLES20.glGenTextures(1, texIds, 0)
        textureId = texIds[0]
        GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, textureId)
        GLES20.glTexParameteri(
            GLES11Ext.GL_TEXTURE_EXTERNAL_OES,
            GLES20.GL_TEXTURE_WRAP_S, GLES20.GL_CLAMP_TO_EDGE
        )
        GLES20.glTexParameteri(
            GLES11Ext.GL_TEXTURE_EXTERNAL_OES,
            GLES20.GL_TEXTURE_WRAP_T, GLES20.GL_CLAMP_TO_EDGE
        )
        GLES20.glTexParameteri(
            GLES11Ext.GL_TEXTURE_EXTERNAL_OES,
            GLES20.GL_TEXTURE_MIN_FILTER, GLES20.GL_LINEAR
        )
        GLES20.glTexParameteri(
            GLES11Ext.GL_TEXTURE_EXTERNAL_OES,
            GLES20.GL_TEXTURE_MAG_FILTER, GLES20.GL_LINEAR
        )

        surfaceTexture = SurfaceTexture(textureId).apply {
            setDefaultBufferSize(frameWidth, frameHeight)
        }

        return surfaceTexture!!
    }

    /**
     * Update the texture from the latest VirtualDisplay frame and draw to encoder surface.
     * Call at each frame interval on the GL thread.
     */
    fun draw() {
        val st = surfaceTexture ?: return
        runCatching { st.updateTexImage() }
        st.getTransformMatrix(transformMatrix)

        GLES20.glClearColor(0f, 0f, 0f, 1f)
        GLES20.glClear(GLES20.GL_COLOR_BUFFER_BIT)

        shader!!.use()

        GLES20.glActiveTexture(GLES20.GL_TEXTURE0)
        GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, textureId)
        GLES20.glUniform1i(texSamplerHandle, 0)

        GLES20.glUniformMatrix4fv(mvpMatrixHandle, 1, false, mvpMatrix, 0)
        GLES20.glUniformMatrix4fv(texMatrixHandle, 1, false, transformMatrix, 0)

        vertexBuffer.position(0)
        GLES20.glVertexAttribPointer(
            positionHandle, COORDS_PER_VERTEX,
            GLES20.GL_FLOAT, false, STRIDE, vertexBuffer
        )
        GLES20.glEnableVertexAttribArray(positionHandle)

        vertexBuffer.position(COORDS_PER_VERTEX)
        GLES20.glVertexAttribPointer(
            texCoordHandle, COORDS_PER_TEXCOORD,
            GLES20.GL_FLOAT, false, STRIDE, vertexBuffer
        )
        GLES20.glEnableVertexAttribArray(texCoordHandle)

        GLES20.glDrawArrays(GLES20.GL_TRIANGLE_STRIP, 0, 4)

        GLES20.glDisableVertexAttribArray(positionHandle)
        GLES20.glDisableVertexAttribArray(texCoordHandle)
    }

    fun getTimestamp(): Long = surfaceTexture?.timestamp ?: 0L

    fun release() {
        surfaceTexture?.release()
        surfaceTexture = null
        if (textureId != 0) {
            GLES20.glDeleteTextures(1, intArrayOf(textureId), 0)
            textureId = 0
        }
        shader?.release()
        shader = null
    }
}
