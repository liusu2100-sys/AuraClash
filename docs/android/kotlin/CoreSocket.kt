package io.github.auraclash.vpn

import android.net.LocalSocket
import android.net.LocalSocketAddress
import org.json.JSONArray
import org.json.JSONObject
import java.io.FileDescriptor
import java.io.IOException

/** 和内核说话的本机套接字，另一头是 core/aura/vpn.go。一次请求一条连接，一行 JSON */
class CoreSocket(private val path: String) {
    fun call(op: String, fd: FileDescriptor? = null, fill: JSONObject.() -> Unit = {}): JSONObject {
        val socket = LocalSocket()
        try {
            socket.connect(LocalSocketAddress(path, LocalSocketAddress.Namespace.FILESYSTEM))
            socket.soTimeout = 15_000
            // 描述符随下一次 write 一起发出去，所以 JSON 要一次写完
            if (fd != null) socket.setFileDescriptorsForSend(arrayOf(fd))
            val request = JSONObject().put("op", op).apply(fill).toString() + "\n"
            socket.outputStream.write(request.toByteArray())
            socket.outputStream.flush()
            val line = socket.inputStream.bufferedReader().readLine() ?: throw IOException("内核没有应答")
            val reply = JSONObject(line)
            if (!reply.optBoolean("ok")) throw IOException(reply.optString("error", "内核拒绝了请求"))
            return reply
        } finally {
            socket.close()
        }
    }

    fun start(fd: FileDescriptor, spec: LaunchSpec) {
        call("start", fd) {
            put("mtu", spec.mtu)
            put("inet4", JSONArray(listOf("${VpnAddress.INET4}/30")))
            if (spec.ipv6) put("inet6", JSONArray(listOf("${VpnAddress.INET6}/126")))
            // 内核自己被排除在 VPN 之外，system 和 mixed 模式会不通，只能用 gvisor
            put("stack", "gvisor")
        }
    }

    fun network(dns: List<String>) {
        call("network") { put("dns", JSONArray(dns)) }
    }
}

/** 虚拟网卡的地址。DNS 地址是网卡地址的下一个，内核按这个规则接管 */
object VpnAddress {
    const val INET4 = "172.19.0.1"
    const val DNS4 = "172.19.0.2"
    const val INET6 = "fdfe:dcba:9876::1"
    const val DNS6 = "fdfe:dcba:9876::2"
}
