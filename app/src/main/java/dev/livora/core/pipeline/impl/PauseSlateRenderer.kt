package dev.livora.core.pipeline.impl

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Typeface
import android.opengl.GLES20
import android.opengl.GLUtils
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.FloatBuffer

/**
 * Renders a cached pure-OLED privacy slate ("STREAM PAUSED / BE RIGHT BACK")
 * on the active EGL context with zero per-frame CPU allocations.
 */
class PauseSlateRenderer {

    private var shader: GlShader? = null
    private var textureId = 0
    private var posHandle = 0
    private var texHandle = 0
    private var samplerHandle = 0
    private var vertexBuffer: FloatBuffer? = null
    private var builtW = 0
    private var builtH = 0

    fun draw(outputW: Int, outputH: Int) {
        if (shader == null || textureId == 0 || builtW != outputW || builtH != outputH) {
            release()
            build(outputW.coerceAtLeast(320), outputH.coerceAtLeast(320))
        }
        val s = shader ?: return
        val vb = vertexBuffer ?: return

        GLES20.glClearColor(0f, 0f, 0f, 1f)
        GLES20.glClear(GLES20.GL_COLOR_BUFFER_BIT)
        s.use()
        GLES20.glActiveTexture(GLES20.GL_TEXTURE0)
        GLES20.glBindTexture(GLES20.GL_TEXTURE_2D, textureId)
        GLES20.glUniform1i(samplerHandle, 0)

        vb.position(0)
        GLES20.glEnableVertexAttribArray(posHandle)
        GLES20.glVertexAttribPointer(posHandle, 2, GLES20.GL_FLOAT, false, 16, vb)

        vb.position(2)
        GLES20.glEnableVertexAttribArray(texHandle)
        GLES20.glVertexAttribPointer(texHandle, 2, GLES20.GL_FLOAT, false, 16, vb)

        GLES20.glDrawArrays(GLES20.GL_TRIANGLE_STRIP, 0, 4)
        GLES20.glDisableVertexAttribArray(posHandle)
        GLES20.glDisableVertexAttribArray(texHandle)
    }

    private fun build(w: Int, h: Int) {
        builtW = w
        builtH = h

        val quad = floatArrayOf(
            -1f, -1f, 0f, 1f,
             1f, -1f, 1f, 1f,
            -1f,  1f, 0f, 0f,
             1f,  1f, 1f, 0f
        )
        vertexBuffer = ByteBuffer.allocateDirect(quad.size * 4)
            .order(ByteOrder.nativeOrder())
            .asFloatBuffer()
            .apply {
                put(quad)
                position(0)
            }

        val s = GlShader(VERTEX_SHADER.trimIndent(), FRAGMENT_SHADER.trimIndent())
        shader = s
        posHandle = s.attrib("aPos")
        texHandle = s.attrib("aTex")
        samplerHandle = s.uniform("uTex")

        val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)
        canvas.drawColor(Color.BLACK)

        val baseUnit = minOf(w, h).toFloat()
        val titlePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = 0xFFF5F3EE.toInt()
            textAlign = Paint.Align.CENTER
            typeface = Typeface.create(Typeface.SANS_SERIF, Typeface.BOLD)
            textSize = baseUnit * 0.068f
            letterSpacing = 0.14f
        }
        val subPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = 0xFF8F8B84.toInt()
            textAlign = Paint.Align.CENTER
            typeface = Typeface.create(Typeface.SANS_SERIF, Typeface.NORMAL)
            textSize = baseUnit * 0.032f
            letterSpacing = 0.18f
        }
        val rulePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = 0xFF2E2E2E.toInt()
            strokeWidth = (baseUnit * 0.003f).coerceAtLeast(2f)
        }
        val cx = w / 2f
        val cy = h / 2f
        canvas.drawText("STREAM PAUSED", cx, cy - baseUnit * 0.01f, titlePaint)
        canvas.drawLine(cx - baseUnit * 0.16f, cy + baseUnit * 0.025f, cx + baseUnit * 0.16f, cy + baseUnit * 0.025f, rulePaint)
        canvas.drawText("BE RIGHT BACK", cx, cy + baseUnit * 0.078f, subPaint)

        val ids = IntArray(1)
        GLES20.glGenTextures(1, ids, 0)
        textureId = ids[0]
        GLES20.glBindTexture(GLES20.GL_TEXTURE_2D, textureId)
        GLES20.glTexParameteri(GLES20.GL_TEXTURE_2D, GLES20.GL_TEXTURE_MIN_FILTER, GLES20.GL_LINEAR)
        GLES20.glTexParameteri(GLES20.GL_TEXTURE_2D, GLES20.GL_TEXTURE_MAG_FILTER, GLES20.GL_LINEAR)
        GLES20.glTexParameteri(GLES20.GL_TEXTURE_2D, GLES20.GL_TEXTURE_WRAP_S, GLES20.GL_CLAMP_TO_EDGE)
        GLES20.glTexParameteri(GLES20.GL_TEXTURE_2D, GLES20.GL_TEXTURE_WRAP_T, GLES20.GL_CLAMP_TO_EDGE)
        GLUtils.texImage2D(GLES20.GL_TEXTURE_2D, 0, bmp, 0)
        bmp.recycle()
    }

    fun release() {
        if (textureId != 0) {
            GLES20.glDeleteTextures(1, intArrayOf(textureId), 0)
            textureId = 0
        }
        shader?.release()
        shader = null
        vertexBuffer = null
        builtW = 0
        builtH = 0
    }

    companion object {
        private const val VERTEX_SHADER = """
            attribute vec4 aPos;
            attribute vec2 aTex;
            varying vec2 vTex;
            void main() {
                gl_Position = aPos;
                vTex = aTex;
            }
        """

        private const val FRAGMENT_SHADER = """
            precision mediump float;
            varying vec2 vTex;
            uniform sampler2D uTex;
            void main() {
                gl_FragColor = texture2D(uTex, vTex);
            }
        """
    }
}
