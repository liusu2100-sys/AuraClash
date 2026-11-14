use super::*;
use crate::guard::{self, GuardPolicy};

pub async fn enable(app: AppHandle, node: String, reset: bool) -> Result<ProtectionStatus, String> {
    let state = app.state::<AppState>();
    let _operation = state.protection.gate.lock().await;
    crate::account::assert_proxy_allowed(&app)?;
    let before = state.protection.record();
    if !before.enabled || before.approval.as_ref().map(|a| a.name.as_str()) != Some(&node) {
        return Err("ROUTING_REQUIRED: 请先开启并核验所选 Claude 专用线路".into());
    }
    if !reset && !before.strict_consent { return Err("STRICT_CONSENT_REQUIRED: 必须确认全机范围与现有连接重置".into()); }
    if state.settings().connection_mode != "tun" || !core::tun_permission() {
        return Err("TUN_REQUIRED: 严格模式需要已授权的虚拟网卡接管".into());
    }
    let service = guard::inspect(&state).await;
    if !service.available { return Err("GUARD_UNAVAILABLE: 请先安装并确认系统助手可用".into()); }
    let endpoint = before.approval.as_ref().and_then(|a| a.endpoint.as_deref()).ok_or("ENDPOINT_REQUIRED: 请先用新版内核重新核验线路")?;
    let endpoint = endpoint.parse::<std::net::SocketAddr>().map_err(|_| "ENDPOINT_REQUIRED")?;
    if !public_address(&endpoint.ip().to_string()) { return Err("ENDPOINT_INVALID".into()); }
    let mut record = before.clone(); record.strict = true; record.strict_consent = true; record.phase = "enabling".into();
    state.protection.save(record)?;
    let result: Result<(), String> = async {
        {
            let _core = state.op_lock.lock().await;
            if core::is_alive(&state) { core::reload(&state).await?; } else { core::start(&state).await?; }
        }
        let bootstrap = GuardPolicy { endpoint: endpoint.ip().to_string(), port: endpoint.port(), tun: String::new() };
        let receipt = guard::action(&state, "arm", service.transaction.as_deref(), Some(&bootstrap), true).await?;
        let mut r = state.protection.record(); r.guard_transaction = receipt.transaction; state.protection.save(r)?;
        if !state.connection.connected() {
            let mut pending = state.protection.record();
            pending.owned_connection = Some(state.connection.status().revision.wrapping_add(1));
            state.protection.save(pending)?;
            let connected = crate::connection::connect_proxy(app.clone()).await?;
            if connected.phase != "connected" { return Err("TUN_CONNECT_FAILED: 系统阻断保留，未确认虚拟网卡接管".into()); }
        }
        let interfaces = crate::connection::owned_tun_interfaces(&state);
        if interfaces.len() != 1 { return Err("TUN_IDENTITY_UNKNOWN".into()); }
        let policy = GuardPolicy { tun: interfaces[0].clone(), ..bootstrap };
        let r = state.protection.record();
        let receipt = guard::action(&state, "arm", r.guard_transaction.as_deref(), Some(&policy), true).await?;
        let mut r = state.protection.record(); r.guard_transaction = receipt.transaction;
        state.protection.save(r)?;
        let _core = state.op_lock.lock().await;
        let proof = verify(&state, NODE).await?;
        if proof.endpoint.as_deref() != before.approval.as_ref().and_then(|a| a.endpoint.as_deref()) { return Err("NODE_ENDPOINT_CHANGED".into()); }
        let mut r = state.protection.record();
        let a = r.approval.as_mut().ok_or("APPROVAL_MISSING")?;
        a.ip = proof.ip; a.country = proof.country; a.sources = proof.sources;
        a.verified_at = profiles::now(); a.expires_at = a.verified_at + TTL;
        r.network = network_identity(); r.phase = "active".into(); r.error = None;
        state.protection.save(r)?;
        let mut out = base_build(&state)?;
        if !overlay(&mut out, &state.protection.record(), &state.settings().active_profile, &network_identity(), profiles::now())? {
            return Err("NODE_IDENTITY_CHANGED".into());
        }
        validate_config(&state)?;
        core::reload(&state).await?;
        close_protected_connections(&state).await?;
        let r = state.protection.record();
        guard::action(&state, "commit", r.guard_transaction.as_deref(), None, false).await?;
        Ok(())
    }.await;
    if let Err(error) = result {
        let g = guard::cached(&state);
        if let Some(tx) = &g.transaction { let _ = guard::action(&state, "block", Some(tx), None, false).await; }
        let mut r = state.protection.record(); r.phase = "blocked".into(); r.error = Some(error.clone());
        r.guard_transaction = guard::cached(&state).transaction;
        if let Some(a) = r.approval.as_mut() { a.expires_at = 0; }
        let _ = state.protection.save(r);
        let _core = state.op_lock.lock().await;
        if core::reload(&state).await.is_err() { core::stop(&state); }
        publish(&app);
        return Err(error);
    }
    crate::connection::recheck(&app).await;
    publish(&app);
    Ok(status(&state))
}

pub async fn disable_inner(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let before = state.protection.record();
    if !before.strict { return Ok(()); }
    let service = guard::inspect(&state).await;
    if !service.installed || !service.available { return Err("GUARD_RECOVERY_REQUIRED: 无法确认系统助手状态，请使用紧急恢复".into()); }
    let _core = state.op_lock.lock().await;
    let mut candidate = before.clone(); candidate.strict = false; candidate.guard_transaction = None;
    *state.protection.record.lock().unwrap() = candidate.clone();
    let result: Result<(), String> = async {
        if core::is_alive(&state) { core::reload(&state).await?; }
        close_protected_connections(&state).await.or_else(|e| if core::is_alive(&state) { Err(e) } else { Ok(()) })?;
        if let Some(tx) = service.transaction.as_deref() { guard::action(&state, "release", Some(tx), None, false).await?; }
        state.protection.save(candidate)?;
        Ok(())
    }.await;
    if let Err(error) = result {
        *state.protection.record.lock().unwrap() = before;
        if core::reload(&state).await.is_err() { core::stop(&state); }
        return Err(error);
    }
    Ok(())
}
#[tauri::command]
pub async fn disable_strict_protection(app: AppHandle) -> Result<ProtectionStatus, String> {
    let state = app.state::<AppState>();
    let _operation = state.protection.gate.lock().await;
    disable_inner(&app).await?;
    crate::connection::recheck(&app).await;
    publish(&app);
    Ok(status(&state))
}
pub fn spawn_heartbeat(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(3)).await;
            let state = app.state::<AppState>();
            if !strict_enabled(&state) { continue; }
            let Ok(_operation) = state.protection.gate.try_lock() else { continue };
            let r = state.protection.record();
            let healthy = core::is_alive(&state) && state.connection.connected() && state.settings().tun_enabled
                && state.protection.runtime_verified.load(Ordering::SeqCst)
                && base_build(&state).ok().and_then(|out| approved_node(&out.config, &r, &state.settings().active_profile, &network_identity(), profiles::now())).is_some();
            let action = if healthy { "heartbeat" } else { "block" };
            if let Some(tx) = r.guard_transaction.as_deref() {
                if let Err(error) = guard::action(&state, action, Some(tx), None, false).await {
                    let mut failed = r; failed.error = Some(error); failed.phase = "blocked".into();
                    let _ = state.protection.save(failed);
                }
            }
            publish(&app);
        }
    });
}
