package io.github.auraclash.vpn

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.VpnService
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.ParcelFileDescriptor
import android.os.RemoteException
import android.os.SystemClock
import java.io.IOException
import java.util.concurrent.CopyOnWriteArraySet

/**
 * VPN 服务，跑在单独的 :vpn 进程里，界面被清掉也不影响。
 *
 * 虚拟网卡的描述符一直由本服务拿着，内核只拿到一份复制。内核崩溃重启期间网卡还在，
 * 流量出不去但不会直连；重启好了再把描述符交给新的内核。
 *
 * 连接、断开、重启都在 handler 的线程上排队执行，不用加锁。主线程只收命令、登记界面。
 */
class AuraVpnService : VpnService() {
    companion object {
        const val ACTION_START = "io.github.auraclash.vpn.START"
        const val ACTION_STOP = "io.github.auraclash.vpn.STOP"
        const val ACTION_CONTROL = "io.github.auraclash.vpn.CONTROL"
        const val MSG_REGISTER = 1
        const val MSG_UNREGISTER = 2
        const val MSG_STATE = 3
        const val MSG_STOP = 4
        private const val CHANNEL = "vpn"
        private const val NOTICE_ID = 1
        private const val MAX_RESTARTS = 3
        private const val RESTART_WINDOW_MS = 300_000L
    }

    private lateinit var thread: HandlerThread
    private lateinit var handler: Handler
    private lateinit var messenger: Messenger
    private val clients = CopyOnWriteArraySet<Messenger>()

    private var spec: LaunchSpec? = null
    private var tun: ParcelFileDescriptor? = null
    private var core: CoreProcess? = null
    private var currentId = 0
    private val restarts = ArrayDeque<Long>()

    /** 主线程也要读，整个换掉，不改里面的字段 */
    @Volatile private var now = VpnState("stopped", "", 0)

    /** 最近一次启动命令的编号。停的时候带上，免得把后来的启动一起停掉 */
    @Volatile private var latestId = 0

    /** 连接中途要求断开。启动内核最长要等 90 秒，不能等它跑完 */
    @Volatile private var cancelled = false

    override fun onCreate() {
        super.onCreate()
        thread = HandlerThread("aura-vpn").apply { start() }
        handler = Handler(thread.looper)
        messenger = Messenger(Handler(Looper.getMainLooper()) { onMessage(it) })
        getSystemService(NotificationManager::class.java)
            .createNotificationChannel(NotificationChannel(CHANNEL, "连接状态", NotificationManager.IMPORTANCE_LOW))
    }

    /** 系统绑定用自带的；界面进程绑定用消息通道 */
    override fun onBind(intent: Intent?): IBinder? =
        if (intent?.action == ACTION_CONTROL) messenger.binder else super.onBind(intent)

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        latestId = startId
        if (intent?.action == ACTION_STOP) {
            requestStop("")
            return START_NOT_STICKY
        }
        // 要在 5 秒内转前台。系统“始终开启”和进程被杀后自动恢复时，intent 可能不是我们发的，也可能为空
        startForegroundNow()
        cancelled = false
        handler.post { begin(startId) }
        return START_STICKY
    }

    private fun requestStop(reason: String) {
        cancelled = true
        val id = latestId
        handler.post { end(reason, id) }
    }

    override fun onRevoke() {
        // 用户换了别的 VPN，或在系统设置里断开。不一定在主线程
        requestStop("VPN 已被系统或其他应用断开")
    }

    override fun onDestroy() {
        cancelled = true
        handler.post {
            release()
            thread.quitSafely()
        }
        super.onDestroy()
    }

    // —— 连接 ——

    private fun begin(id: Int) {
        currentId = id
        if (now.state == "starting" || now.state == "running") return
        // 排在一次断开后面执行时，前台状态已经被它取消了，要重新转
        startForegroundNow()
        val spec = LaunchSpec.load(this) ?: return end("请打开 AuraClash 连接一次", id)
        if (prepare(this) != null) return end("没有 VPN 授权，请打开 AuraClash 重新连接", id)
        this.spec = spec
        restarts.clear()
        update("starting")
        try {
            // 先起内核再建网卡：配置有问题时用户不会断网
            core = startCore(spec)
            val opened = open(spec) ?: throw IOException("系统没有建立 VPN 通道")
            tun = opened
            core!!.socket.start(opened.fileDescriptor, spec)
            watchNetwork()
            update("running", startedAt = System.currentTimeMillis())
        } catch (e: Exception) {
            end(if (cancelled) "" else e.message ?: e.javaClass.simpleName, id)
        }
    }

    private fun startCore(spec: LaunchSpec): CoreProcess {
        val next = CoreProcess(this, spec) { reason -> handler.post { coreExited(reason) } }
        try {
            next.start { cancelled }
        } catch (e: Exception) {
            next.stop()
            throw e
        }
        return next
    }

    private fun open(spec: LaunchSpec): ParcelFileDescriptor? {
        val builder = Builder()
            .setSession("AuraClash")
            .setMtu(spec.mtu)
            .addAddress(VpnAddress.INET4, 30)
            .addRoute("0.0.0.0", 0)
            .addDnsServer(VpnAddress.DNS4)
            .setConfigureIntent(openApp())
        // 没加 IPv6 地址时，系统会拦住所有 IPv6 流量，不会从旁边漏出去
        if (spec.ipv6) {
            builder.addAddress(VpnAddress.INET6, 126).addRoute("::", 0).addDnsServer(VpnAddress.DNS6)
        }
        if (Build.VERSION.SDK_INT >= 29) builder.setMetered(false)
        // 内核和本应用同一个 uid，不能走 VPN，否则绕回自己。两种名单不能混用
        if (spec.appsMode == "only") {
            val count = (spec.apps - packageName).count { added(it) { name -> builder.addAllowedApplication(name) } }
            // 一个都没加上时系统会当成“全部应用”，连自己也进去了
            if (count == 0) throw IOException("没有选中任何已安装的应用")
        } else {
            builder.addDisallowedApplication(packageName)
            if (spec.appsMode == "except") {
                (spec.apps - packageName).forEach { added(it) { name -> builder.addDisallowedApplication(name) } }
            }
        }
        return builder.establish()
    }

    private fun added(name: String, add: (String) -> Unit): Boolean = try {
        add(name)
        true
    } catch (_: PackageManager.NameNotFoundException) {
        false // 已经卸载
    }

    private fun coreExited(reason: String) {
        if (now.state != "running") return
        val time = SystemClock.elapsedRealtime()
        restarts.addLast(time)
        while (time - restarts.first() > RESTART_WINDOW_MS) restarts.removeFirst()
        // 反复退出就放开，不让用户一直断网
        if (restarts.size > MAX_RESTARTS) return end("内核反复退出：$reason", currentId)
        val spec = this.spec ?: return end(reason, currentId)
        val tun = this.tun ?: return end(reason, currentId)
        val since = now.startedAt
        update("starting", since)
        try {
            core = startCore(spec)
            core!!.socket.start(tun.fileDescriptor, spec)
            update("running", since)
        } catch (e: Exception) {
            end(if (cancelled) "" else e.message ?: reason, currentId)
        }
    }

    private fun end(reason: String, id: Int) {
        if (core != null || tun != null) update("stopping", now.startedAt)
        release()
        update(if (reason.isEmpty()) "stopped" else "error", error = reason)
        stopForeground(STOP_FOREGROUND_REMOVE)
        // 这之后又来了启动命令的话，编号对不上，服务不会停
        stopSelf(id)
    }

    private fun release() {
        unwatchNetwork()
        // 内核手里有一份描述符，它不退网卡就还在，所以先停内核再关自己的
        core?.stop()
        core = null
        tun?.close()
        tun = null
    }

    // —— 切换网络 ——

    private var network = ""
    private var dns: List<String> = emptyList()
    private val flush = Runnable {
        if (now.state == "running") runCatching { core?.socket?.network(dns) }
    }

    /** 本应用不走 VPN，这里看到的就是真正的 Wi-Fi 或移动网络 */
    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onLinkPropertiesChanged(changed: Network, properties: LinkProperties) {
            val servers = properties.dnsServers.mapNotNull { it.hostAddress }
            val key = "$changed $servers"
            if (key == network) return
            val first = network.isEmpty()
            network = key
            dns = servers
            handler.removeCallbacks(flush)
            handler.postDelayed(flush, if (first) 0 else 800)
        }
    }

    private fun watchNetwork() {
        network = ""
        getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(callback, handler)
    }

    private fun unwatchNetwork() {
        handler.removeCallbacks(flush)
        runCatching { getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(callback) }
    }

    // —— 状态和通知 ——

    private fun onMessage(message: Message): Boolean {
        when (message.what) {
            MSG_REGISTER -> message.replyTo?.let {
                clients += it
                send(it)
            }
            MSG_UNREGISTER -> message.replyTo?.let { clients -= it }
            MSG_STOP -> requestStop("")
            else -> return false
        }
        return true
    }

    private fun update(state: String, startedAt: Long = 0, error: String = "") {
        now = VpnState(state, error, startedAt)
        if (state == "starting" || state == "running") {
            getSystemService(NotificationManager::class.java).notify(NOTICE_ID, notice())
        }
        clients.forEach { send(it) }
    }

    private fun send(client: Messenger) {
        val current = now
        val message = Message.obtain(null, MSG_STATE)
        message.data = Bundle().apply {
            putString("state", current.state)
            putString("error", current.error)
            putLong("startedAt", current.startedAt)
        }
        try {
            client.send(message)
        } catch (_: RemoteException) {
            clients -= client
        }
    }

    private fun startForegroundNow() {
        if (Build.VERSION.SDK_INT >= 34) {
            try {
                startForeground(NOTICE_ID, notice(), ServiceInfo.FOREGROUND_SERVICE_TYPE_SYSTEM_EXEMPTED)
            } catch (_: Exception) {
                // 这种类型只给系统认可的 VPN 应用用。授权被撤掉时不给，又必须在 5 秒内转前台，换一种
                startForeground(NOTICE_ID, notice(), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
            }
        } else {
            startForeground(NOTICE_ID, notice())
        }
    }

    private fun notice(): Notification {
        val text = if (now.state == "running") spec?.title.orEmpty().ifEmpty { "已连接" } else "正在连接"
        val stop = PendingIntent.getService(
            this, 0, Intent(this, AuraVpnService::class.java).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE,
        )
        return Notification.Builder(this, CHANNEL)
            .setContentTitle("AuraClash")
            .setContentText(text)
            .setSmallIcon(applicationInfo.icon)
            .setContentIntent(openApp())
            .setOngoing(true)
            .setShowWhen(false)
            .addAction(Notification.Action.Builder(null, "断开", stop).build())
            .build()
    }

    private fun openApp(): PendingIntent = PendingIntent.getActivity(
        this, 0, packageManager.getLaunchIntentForPackage(packageName) ?: Intent(), PendingIntent.FLAG_IMMUTABLE,
    )
}
