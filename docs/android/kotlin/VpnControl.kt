package io.github.auraclash.vpn

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.RemoteException

class VpnState(val state: String, val error: String, val startedAt: Long)

/** 界面进程里控制 VPN 服务。服务在 :vpn 进程，用消息通道来往 */
class VpnControl(private val context: Context, private val onState: (VpnState) -> Unit) {
    private var service: Messenger? = null

    private val inbox = Messenger(Handler(Looper.getMainLooper()) { message ->
        if (message.what != AuraVpnService.MSG_STATE) return@Handler false
        val data = message.data
        onState(VpnState(data.getString("state", "stopped"), data.getString("error", ""), data.getLong("startedAt")))
        true
    })

    private val connection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName, binder: IBinder) {
            service = Messenger(binder)
            send(AuraVpnService.MSG_REGISTER)
        }

        override fun onServiceDisconnected(name: ComponentName) {
            // :vpn 进程没了。系统会按 START_STICKY 拉起来，连上后会再收到 onServiceConnected
            service = null
            onState(VpnState("stopped", "VPN 服务意外退出", 0))
        }
    }

    fun bind() {
        context.bindService(intent(AuraVpnService.ACTION_CONTROL), connection, Context.BIND_AUTO_CREATE)
    }

    fun unbind() {
        send(AuraVpnService.MSG_UNREGISTER)
        runCatching { context.unbindService(connection) }
        service = null
    }

    fun start(specJson: String) {
        LaunchSpec.save(context, specJson)
        context.startForegroundService(intent(AuraVpnService.ACTION_START))
    }

    fun stop() {
        if (!send(AuraVpnService.MSG_STOP)) context.startService(intent(AuraVpnService.ACTION_STOP))
    }

    private fun send(what: Int): Boolean {
        val target = service ?: return false
        return try {
            target.send(Message.obtain(null, what).apply { replyTo = inbox })
            true
        } catch (_: RemoteException) {
            false
        }
    }

    private fun intent(action: String) = Intent(context, AuraVpnService::class.java).setAction(action)
}
