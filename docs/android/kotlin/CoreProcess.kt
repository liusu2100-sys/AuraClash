package io.github.auraclash.vpn

import android.content.Context
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

/**
 * 内核进程。程序是安装包里的 libauracore.so：安卓 10 起不能执行数据目录里的文件，
 * 只有安装时解压到 nativeLibraryDir 的可以，所以名字要像动态库。
 *
 * 要在 :vpn 进程里用。界面进程里有 WebView，在那里拉起子进程会把界面卡死。
 */
class CoreProcess(private val context: Context, private val spec: LaunchSpec, private val onExit: (String) -> Unit) {
    private val dir = File(context.filesDir, "vpn")
    private val log = File(dir, "core.log")
    private val socketFile = File(dir, "core.sock")
    val socket = CoreSocket(socketFile.path)

    private var process: Process? = null
    @Volatile private var stopping = false

    /** 拉起内核，等到它能应答。失败或中途取消时抛异常，里面有内核最后的报错 */
    fun start(cancelled: () -> Boolean) {
        dir.mkdirs()
        socketFile.delete()
        val binary = File(context.applicationInfo.nativeLibraryDir, "libauracore.so")
        if (!binary.canExecute()) throw IOException("找不到内核程序：$binary")
        val started = ProcessBuilder(
            binary.path, "-d", spec.home, "-f", spec.config,
            "-ext-ctl", "127.0.0.1:${spec.controllerPort}", "-aura-ctl", "127.0.0.1:${spec.auraPort}",
            "-secret", spec.secret, "-vpn-socket", socketFile.path, "-watch-parent",
        ).directory(dir).redirectErrorStream(true).redirectOutput(log).start()
        process = started
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(90) // 第一次要下载规则数据
        while (true) {
            if (!started.isAlive) throw IOException(lastError())
            if (socketFile.exists() && runCatching { socket.call("status") }.isSuccess) break
            if (cancelled()) throw IOException("已取消")
            if (System.nanoTime() > deadline) throw IOException("等待内核就绪超时")
            Thread.sleep(100)
        }
        thread(name = "aura-core-wait", isDaemon = true) {
            started.waitFor()
            if (!stopping) onExit(lastError())
        }
    }

    /** 先请内核自己收尾（保存用量），3 秒不退再强杀 */
    fun stop() {
        stopping = true
        val current = process ?: return
        process = null
        runCatching {
            val http = URL("http://127.0.0.1:${spec.auraPort}/aura/shutdown").openConnection() as HttpURLConnection
            http.requestMethod = "POST"
            http.setRequestProperty("Authorization", "Bearer ${spec.secret}")
            http.connectTimeout = 500
            http.readTimeout = 1500
            http.responseCode
            http.disconnect()
        }
        if (!current.waitFor(3, TimeUnit.SECONDS)) current.destroyForcibly()
        socketFile.delete()
    }

    private fun lastError(): String {
        val lines = runCatching { log.readLines().takeLast(200) }.getOrDefault(emptyList())
        val hit = lines.lastOrNull { "level=fatal" in it || "level=error" in it || "失败" in it } ?: return "内核意外退出"
        return hit.substringAfter("msg=", hit).trim('"')
    }
}
