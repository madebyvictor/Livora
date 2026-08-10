package dev.livora.core.pipeline.impl

import android.opengl.GLES20
import android.util.Log

private const val TAG = "[LivoraGlShader]"

/**
 * Compiles and links a GLSL vertex + fragment shader pair into a GL program.
 * Stores attribute and uniform locations for reuse across frames.
 */
class GlShader(vertSrc: String, fragSrc: String) {

    val program: Int

    init {
        val vert = compile(GLES20.GL_VERTEX_SHADER, vertSrc)
        val frag = compile(GLES20.GL_FRAGMENT_SHADER, fragSrc)
        program = GLES20.glCreateProgram()
        check(program != 0) { "GL program creation failed" }
        GLES20.glAttachShader(program, vert)
        GLES20.glAttachShader(program, frag)
        GLES20.glLinkProgram(program)
        val linkStatus = IntArray(1)
        GLES20.glGetProgramiv(program, GLES20.GL_LINK_STATUS, linkStatus, 0)
        if (linkStatus[0] != GLES20.GL_TRUE) {
            val log = GLES20.glGetProgramInfoLog(program)
            GLES20.glDeleteProgram(program)
            throw RuntimeException("GL program link failed: $log")
        }
        GLES20.glDeleteShader(vert)
        GLES20.glDeleteShader(frag)
        Log.i(TAG, "[INFO] Shader program compiled and linked (id=$program)")
    }

    fun use() = GLES20.glUseProgram(program)

    fun attrib(name: String): Int = GLES20.glGetAttribLocation(program, name)
    fun uniform(name: String): Int = GLES20.glGetUniformLocation(program, name)

    fun release() = GLES20.glDeleteProgram(program)

    private fun compile(type: Int, src: String): Int {
        val shader = GLES20.glCreateShader(type)
        check(shader != 0) { "GL shader creation failed (type=$type)" }
        GLES20.glShaderSource(shader, src)
        GLES20.glCompileShader(shader)
        val status = IntArray(1)
        GLES20.glGetShaderiv(shader, GLES20.GL_COMPILE_STATUS, status, 0)
        if (status[0] != GLES20.GL_TRUE) {
            val log = GLES20.glGetShaderInfoLog(shader)
            GLES20.glDeleteShader(shader)
            throw RuntimeException("GL shader compile failed: $log")
        }
        return shader
    }
}
