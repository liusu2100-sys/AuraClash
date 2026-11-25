package io.github.auraclash.vpn

import android.app.Activity
import android.net.VpnService
import android.webkit.WebView
import androidx.activity.result.ActivityResult
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

@InvokeArg
class StartArgs {
    lateinit var spec: String
}

@InvokeArg
class WatchArgs {
    lateinit var channel: Channel
}

/** Rust 那边是 src-tauri/src/vpn.rs。只给 Rust 调用，不开放给网页 */
@TauriPlugin
class VpnPlugin(private val activity: Activity) : Plugin(activity) {
    private var last = VpnState("stopped", "", 0)
    private var channel: Channel? = null
    private val control = VpnControl(activity.applicationContext) {
        last = it
        channel?.send(json(it))
    }

    override fun load(webView: WebView) {
        control.bind()
    }

    override fun onDestroy() {
        control.unbind()
    }

    /** 没授权过时弹系统的确认框。每次连接前都要调用，用户可能换过别的 VPN */
    @Command
    fun prepare(invoke: Invoke) {
        val intent = VpnService.prepare(activity)
        if (intent == null) {
            invoke.resolve(JSObject().put("granted", true))
        } else {
            startActivityForResult(invoke, intent, "prepared")
        }
    }

    @ActivityCallback
    fun prepared(invoke: Invoke, result: ActivityResult) {
        invoke.resolve(JSObject().put("granted", result.resultCode == Activity.RESULT_OK))
    }

    @Command
    fun start(invoke: Invoke) {
        try {
            control.start(invoke.parseArgs(StartArgs::class.java).spec)
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject(e.message ?: "启动 VPN 服务失败")
        }
    }

    @Command
    fun stop(invoke: Invoke) {
        control.stop()
        invoke.resolve()
    }

    @Command
    fun status(invoke: Invoke) {
        invoke.resolve(json(last))
    }

    /** 之后每次状态变化都从这个通道送回 Rust */
    @Command
    fun watch(invoke: Invoke) {
        channel = invoke.parseArgs(WatchArgs::class.java).channel
        channel?.send(json(last))
        invoke.resolve()
    }

    private fun json(s: VpnState): JSObject =
        JSObject().put("state", s.state).put("error", s.error).put("startedAt", s.startedAt)
}
