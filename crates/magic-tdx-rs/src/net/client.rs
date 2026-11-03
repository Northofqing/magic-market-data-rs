use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::error::{Result, TdxError};
use crate::error_codes::ErrorCode;
use crate::net::connection::TcpConnection;
use crate::net::isolation::IsolationScope;
use crate::net::packet::{ResponseHeader, RSP_HEADER_LEN};
use crate::net::pool::{ConnectionPool, PoolConfig, PoolStats};
use crate::net::utils::{self, RateLimiter};
use crate::protocol::constants::*;
use crate::protocol::parsers::*;
use crate::protocol::types::*;
use crate::sync;
use crate::{logd, loge, logi, logw};

/// 日K及以上周期拿到空响应时的换台次数 (历史行为, 分钟线不换)
const EMPTY_RETRY_ATTEMPTS: usize = 3;

/// 服务器谎报行数 (声明 N 行却一个字节都不给) 时的换台次数。
///
/// 一次调用连续撞上多台不供数的服务器是常态 —— 2026-09-23 实测 PRIMARY 十台
/// 全部如此 —— 所以预算给足。每撞上一台就拉黑一台, 后续调用不会再撞同一台,
/// 因此这个上限只影响一轮的收敛速度, 不会让调用方一直等下去。
const SERVER_FAULT_ATTEMPTS: usize = 8;

/// Blacklist TTL: an E2103-class fault rotates a server out, but the entry
/// must expire so a recovered server re-enters rotation (an untimed
/// blacklist had no path back during the 2026-10-14/15 outage window).
const SERVER_BLOCK_TTL: Duration = Duration::from_secs(30 * 60);

/// 缓存条目
struct CacheEntry<T> {
    data: T,
    expires_at: Instant,
}

trait ProbeSession {
    fn handshake(&mut self) -> Result<()>;
    fn send(&mut self, packet: &[u8]) -> Result<()>;
    fn recv(&mut self, len: usize) -> Result<Vec<u8>>;
}

impl ProbeSession for TcpConnection {
    fn handshake(&mut self) -> Result<()> {
        utils::perform_handshake(self)
    }

    fn send(&mut self, packet: &[u8]) -> Result<()> {
        TcpConnection::send(self, packet)
    }

    fn recv(&mut self, len: usize) -> Result<Vec<u8>> {
        TcpConnection::recv(self, len)
    }
}

fn send_probe_request_and_read_response(session: &mut impl ProbeSession) -> Result<()> {
    let mut packet = Vec::with_capacity(18);
    packet.extend_from_slice(&[
        0x0c, 0x0c, 0x18, 0x6c, 0x00, 0x01, 0x08, 0x00, 0x08, 0x00, 0x4e, 0x04,
    ]);
    packet.extend_from_slice(&1u16.to_le_bytes());
    packet.extend_from_slice(&[0x75, 0xc7, 0x33, 0x01]);
    session.send(&packet)?;
    let head = session.recv(RSP_HEADER_LEN)?;
    let header = ResponseHeader::parse(&head)?;
    let body_size = header.zip_size as usize;
    let mut body = Vec::with_capacity(body_size);
    while body.len() < body_size {
        body.extend_from_slice(&session.recv(body_size - body.len())?);
    }
    Ok(())
}

fn probe_one<S>(connect: impl FnOnce() -> Result<S>) -> Result<(f64, f64, f64)>
where
    S: ProbeSession,
{
    let tcp_start = Instant::now();
    let mut session = connect()?;
    let tcp_ms = tcp_start.elapsed().as_secs_f64() * 1000.0;
    let handshake_start = Instant::now();
    session.handshake()?;
    let handshake_ms = handshake_start.elapsed().as_secs_f64() * 1000.0;
    let api_start = Instant::now();
    send_probe_request_and_read_response(&mut session)?;
    let api_ms = api_start.elapsed().as_secs_f64() * 1000.0;
    Ok((tcp_ms, handshake_ms, api_ms))
}

struct HeartbeatWorker {
    stop: Arc<AtomicBool>,
    handle: std::thread::JoinHandle<()>,
}

impl HeartbeatWorker {
    fn stop(self) {
        self.stop.store(true, Ordering::SeqCst);
        self.handle.thread().unpark();
        let _ = self.handle.join();
    }
}

/// TDX 行情客户端
pub struct TdxHqClient {
    pool: Mutex<Arc<ConnectionPool>>,
    connected: Arc<AtomicBool>,
    auto_retry: AtomicBool,
    heartbeat: Mutex<Option<HeartbeatWorker>>,
    last_server: Arc<Mutex<Option<(String, u16)>>>,
    count_cache: Mutex<HashMap<u8, CacheEntry<u16>>>,
    list_cache: Mutex<HashMap<u8, CacheEntry<Vec<SecurityInfo>>>>,
    cache_ttl: Mutex<Duration>,
    connect_timeout: Mutex<f64>,
    /// 用户自定义优先服务器列表 (为空时使用 PRIMARY_SERVERS)
    server_list: Mutex<Vec<(String, String, u16)>>,
    /// 黑名单服务器列表 (IP, 端口)
    blocked_servers: Mutex<Vec<(String, u16, Instant)>>,
    /// 速率限制器: 默认 (50 req/s)
    rate_limiter: RateLimiter,
    /// 速率限制器: 日K 级别 (15 req/s)
    rate_limiter_daily: RateLimiter,
    /// 速率限制器: 分时级别 (10 req/s, 不允许解禁)
    rate_limiter_minute: RateLimiter,
    /// 复权上下文数据量档位 (默认 Mid ≈ 20 年), 以 u8 存储
    fq_context_tier: AtomicU8,
    isolation: Option<Arc<IsolationScope>>,
}

impl Default for TdxHqClient {
    fn default() -> Self {
        Self::new()
    }
}

impl TdxHqClient {
    pub fn new() -> Self {
        Self::new_with_isolation(None)
    }

    pub(super) fn new_with_isolation(isolation: Option<Arc<IsolationScope>>) -> Self {
        // 设置握手回调，让连接池自动为新连接执行握手
        let config = PoolConfig {
            handshake_fn: Some(Box::new(|conn: &mut TcpConnection| -> Result<()> {
                utils::perform_handshake(conn)
            })),
            ..PoolConfig::default()
        };
        let default_server = match &isolation {
            Some(scope) => {
                let endpoint = scope.first_endpoint();
                (endpoint.ip().to_string(), endpoint.port())
            }
            None => (PRIMARY_SERVERS[0].1.to_string(), PRIMARY_SERVERS[0].2),
        };
        Self {
            pool: Mutex::new(Arc::new(ConnectionPool::new_single_with_isolation(
                default_server,
                config,
                isolation.clone(),
            ))),
            connected: Arc::new(AtomicBool::new(false)),
            auto_retry: AtomicBool::new(true),
            heartbeat: Mutex::new(None),
            last_server: Arc::new(Mutex::new(None)),
            count_cache: Mutex::new(HashMap::new()),
            list_cache: Mutex::new(HashMap::new()),
            cache_ttl: Mutex::new(Duration::from_secs(30)),
            connect_timeout: Mutex::new(CONNECT_TIMEOUT),
            server_list: Mutex::new(Vec::new()),
            blocked_servers: Mutex::new(Vec::new()),
            rate_limiter: RateLimiter::new(20), // 默认 50 req/s
            rate_limiter_daily: RateLimiter::new(67), // 日K 15 req/s
            rate_limiter_minute: RateLimiter::new(100), // 分时 10 req/s (不允许解禁)
            fq_context_tier: AtomicU8::new(utils::FqContextTier::default() as u8),
            isolation,
        }
    }

    fn reject_isolated_runtime(&self) -> Result<()> {
        match &self.isolation {
            Some(scope) => Err(scope.runtime_error()),
            None => Ok(()),
        }
    }

    #[cfg(feature = "test-support")]
    pub(super) fn check_isolated_idle(
        &self,
        scope: &Arc<IsolationScope>,
        deadline: Instant,
    ) -> Result<()> {
        if !self
            .isolation
            .as_ref()
            .is_some_and(|own| Arc::ptr_eq(own, scope))
            || self.connected.load(Ordering::SeqCst)
            || crate::net::isolation::lock_until(&self.heartbeat, deadline)?.is_some()
            || crate::net::isolation::lock_until(&self.last_server, deadline)?.is_some()
        {
            return Err(TdxError::Connection(
                "isolated Hq idle-close invariant failed".into(),
            ));
        }
        crate::net::isolation::lock_until(&self.pool, deadline)?
            .check_isolated_idle(scope, deadline)
    }

    // New private staged-handshake accessors; public Hq connect remains refused.
    #[cfg(feature = "test-support")]
    pub(super) fn isolated_pool_handle(
        &self,
        scope: &Arc<IsolationScope>,
        deadline: Instant,
    ) -> Result<std::sync::MutexGuard<'_, Arc<ConnectionPool>>> {
        if !self
            .isolation
            .as_ref()
            .is_some_and(|own| Arc::ptr_eq(own, scope))
        {
            return Err(TdxError::Connection("isolated Hq scope mismatch".into()));
        }
        crate::net::isolation::lock_until(&self.pool, deadline)
    }

    #[cfg(feature = "test-support")]
    pub(super) fn isolated_server_guard(
        &self,
        deadline: Instant,
    ) -> Result<std::sync::MutexGuard<'_, Option<(String, u16)>>> {
        crate::net::isolation::lock_until(&self.last_server, deadline)
    }

    #[cfg(feature = "test-support")]
    pub(super) fn isolated_no_worker(&self, deadline: Instant) -> Result<()> {
        if crate::net::isolation::lock_until(&self.heartbeat, deadline)?.is_some() {
            return Err(TdxError::Connection(
                "isolated heartbeat worker present".into(),
            ));
        }
        Ok(())
    }

    #[cfg(feature = "test-support")]
    pub(super) fn isolated_connected_flag(&self) -> &AtomicBool {
        &self.connected
    }

    /// 检查代码是否为板块代码 (88xxxx)，如果是则返回错误
    fn check_not_block_code(&self, code: &str) -> Result<()> {
        if crate::error_codes::is_block_code(code) {
            return Err(TdxError::coded(
                ErrorCode::BLOCK_CODE_IN_GENERAL_CLIENT,
                format!("code={}", code),
            ));
        }
        Ok(())
    }

    /// 连接到 TDX 服务器
    pub fn connect(&self, ip: &str, port: u16, timeout: Option<f64>) -> Result<bool> {
        self.reject_isolated_runtime()?;
        self.connect_internal(ip, port, timeout, true)
    }

    /// 连接到任意可用服务器
    ///
    /// 遍历顺序: 上次成功服务器 → 用户自定义列表 → PRIMARY_SERVERS → ALL_KNOWN_SERVERS
    /// 黑名单中的服务器会被自动跳过 (v0.6.7)。
    ///
    /// ## 优化 (v0.6.7)
    ///
    /// - 优先尝试上次成功连接的服务器，避免每次都从头遍历
    /// - 已连接时直接返回，不重复连接
    pub fn connect_to_any(&self, timeout: Option<f64>) -> Result<bool> {
        self.reject_isolated_runtime()?;
        // 0) 已连接时直接返回
        if self.connected.load(Ordering::SeqCst) {
            return Ok(true);
        }

        // The per-candidate failures used to be discarded entirely, which is
        // why the 2026-10-14/15 outage could only be diagnosed with hand-rolled
        // probes; keep a compact summary of what happened last.
        let mut attempted = 0_usize;
        let mut blocked_skips = 0_usize;
        let mut last_error: Option<String> = None;

        // 0.5) 优先尝试上次成功的服务器
        {
            // connect_internal updates last_server after the handshake. Snapshot
            // it before I/O so that update cannot re-enter the same state lock.
            let last = sync::lock(&self.last_server, "last server")?.clone();
            if let Some((ip, port)) = last {
                if self.is_server_blocked(&ip, port) {
                    blocked_skips += 1;
                } else {
                    attempted += 1;
                    match self.connect_internal(&ip, port, timeout, false) {
                        Ok(true) => return Ok(true),
                        Ok(false) => {
                            last_error = Some(format!("{ip}:{port}: connection did not complete"))
                        }
                        Err(error) => last_error = Some(format!("{ip}:{port}: {error}")),
                    }
                }
            }
        }

        // 1) 用户自定义列表
        {
            let list = sync::lock(&self.server_list, "server list")?;
            for (_, ip, port) in list.iter() {
                if self.is_server_blocked(ip, *port) {
                    blocked_skips += 1;
                    continue;
                }
                attempted += 1;
                match self.connect_internal(ip, *port, timeout, false) {
                    Ok(true) => return Ok(true),
                    Ok(false) => {
                        last_error = Some(format!("{ip}:{port}: connection did not complete"))
                    }
                    Err(error) => last_error = Some(format!("{ip}:{port}: {error}")),
                }
            }
        }

        // 2) PRIMARY_SERVERS (优先组)
        for &(_, ip, port) in PRIMARY_SERVERS {
            if self.is_server_blocked(ip, port) {
                blocked_skips += 1;
                continue;
            }
            attempted += 1;
            match self.connect_internal(ip, port, timeout, false) {
                Ok(true) => return Ok(true),
                Ok(false) => last_error = Some(format!("{ip}:{port}: connection did not complete")),
                Err(error) => last_error = Some(format!("{ip}:{port}: {error}")),
            }
        }

        // 3) ALL_KNOWN_SERVERS (兜底)
        for &(_, ip, port) in ALL_KNOWN_SERVERS {
            if self.is_server_blocked(ip, port) {
                blocked_skips += 1;
                continue;
            }
            attempted += 1;
            match self.connect_internal(ip, port, timeout, false) {
                Ok(true) => return Ok(true),
                Ok(false) => last_error = Some(format!("{ip}:{port}: connection did not complete")),
                Err(error) => last_error = Some(format!("{ip}:{port}: {error}")),
            }
        }

        loge!(
            "hq",
            "all servers unreachable (tried user/primary/all_known lists; attempted={attempted}, blocked_skipped={blocked_skips}, last_error={})",
            last_error.as_deref().unwrap_or("none")
        );
        Err(crate::error_codes::ErrorCode::CONNECTION_FAILED.err("all servers unreachable"))
    }

    // ================================================================
    // 服务器列表管理
    // ================================================================

    /// 设置自定义优先服务器列表 (替换默认 PRIMARY_SERVERS)
    pub fn set_servers(&self, servers: &[(&str, &str, u16)]) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: immutable isolated scope cannot be reconfigured.
            return;
        }
        let mut list = sync::lock_recover(&self.server_list, "server list");
        list.clear();
        for &(name, ip, port) in servers {
            list.push((name.to_string(), ip.to_string(), port));
        }
    }

    /// 在优先列表头部添加一台服务器
    pub fn add_server(&self, name: &str, ip: &str, port: u16) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: immutable isolated scope cannot be reconfigured.
            return;
        }
        let mut list = sync::lock_recover(&self.server_list, "server list");
        list.insert(0, (name.to_string(), ip.to_string(), port));
    }

    /// 按响应时间重排优先服务器顺序 (最快在前)
    ///
    /// `sorted`: 由 probe_servers() 返回的排序结果, 取前N台
    pub fn reorder_servers(&self, sorted: &[(&str, &str, u16)]) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: immutable isolated scope cannot be reconfigured.
            return;
        }
        let mut list = sync::lock_recover(&self.server_list, "server list");
        list.clear();
        for &(name, ip, port) in sorted {
            list.push((name.to_string(), ip.to_string(), port));
        }
    }

    // ================================================================
    // 黑名单管理 (v0.6.7)
    // ================================================================

    /// 将服务器加入黑名单
    ///
    /// 黑名单中的服务器在 `connect_to_any` 和 `reconnect_to_another_server` 中被跳过。
    /// 适用于用户已知某台服务器在当前网络环境下不可用的情况。
    ///
    /// # 示例
    ///
    /// ```ignore
    /// let client = TdxHqClient::new();
    /// client.block_server("183.60.224.177", 7709);  // 屏蔽广发13
    /// client.connect_to_any(None)?;  // 自动跳过黑名单服务器
    /// ```
    pub fn block_server(&self, ip: &str, port: u16) {
        self.block_server_for(ip, port, SERVER_BLOCK_TTL);
    }

    /// Blacklist a server for an explicit duration (tests use short TTLs).
    fn block_server_for(&self, ip: &str, port: u16, ttl: Duration) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: no mutation of isolated runtime configuration.
            return;
        }
        let now = Instant::now();
        let mut blocked = sync::lock_recover(&self.blocked_servers, "blocked servers");
        blocked.retain(|(_, _, until)| *until > now);
        if !blocked.iter().any(|(i, p, _)| i == ip && *p == port) {
            blocked.push((ip.to_string(), port, now + ttl));
            logi!(
                "hq",
                "server {}:{} added to blacklist (ttl {}s)",
                ip,
                port,
                ttl.as_secs()
            );
        }
    }

    /// 从黑名单移除服务器
    pub fn unblock_server(&self, ip: &str, port: u16) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: no mutation of isolated runtime configuration.
            return;
        }
        let mut blocked = sync::lock_recover(&self.blocked_servers, "blocked servers");
        blocked.retain(|(i, p, _)| i != ip || *p != port);
        logi!("hq", "server {}:{} removed from blacklist", ip, port);
    }

    /// 获取黑名单列表
    pub fn blocked_servers(&self) -> Vec<(String, u16)> {
        let now = Instant::now();
        sync::lock_recover(&self.blocked_servers, "blocked servers")
            .iter()
            .filter(|(_, _, until)| *until > now)
            .map(|(ip, port, _)| (ip.clone(), *port))
            .collect()
    }

    /// Returns the server backing the current connection, when known.
    pub fn connected_server(&self) -> Option<(String, u16)> {
        sync::lock_recover(&self.last_server, "last server").clone()
    }

    /// 清空黑名单
    pub fn clear_blocked_servers(&self) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: no reset or reopening of isolated runtime.
            return;
        }
        sync::lock_recover(&self.blocked_servers, "blocked servers").clear();
        logi!("hq", "server blacklist cleared");
    }

    /// 检查服务器是否在黑名单中
    fn is_server_blocked(&self, ip: &str, port: u16) -> bool {
        let now = Instant::now();
        let blocked = sync::lock_recover(&self.blocked_servers, "blocked servers");
        blocked
            .iter()
            .any(|(i, p, until)| i == ip && *p == port && *until > now)
    }

    /// 探测所有已知服务器, 返回按 API 响应时间升序排列的结果
    ///
    /// 返回: Vec<(名称, IP, 端口, TCP延迟ms, 握手延迟ms, API延迟ms)>
    /// 不修改当前优先列表。用户根据结果自行调用 reorder_servers()
    pub fn probe_servers(
        &self,
        timeout_secs: f64,
    ) -> Vec<(&'static str, &'static str, u16, f64, f64, f64)> {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: no probe I/O; empty is NOT source data/admission.
            return Vec::new();
        }
        let mut results = Vec::new();

        for &(name, ip, port) in ALL_KNOWN_SERVERS {
            match probe_one(|| TcpConnection::connect(ip, port, timeout_secs)) {
                Ok((tcp_ms, handshake_ms, api_ms)) => {
                    results.push((name, ip, port, tcp_ms, handshake_ms, api_ms));
                }
                Err(_) => continue,
            }
        }

        results.sort_by(|left, right| left.5.total_cmp(&right.5));
        results
    }

    fn connect_internal(
        &self,
        ip: &str,
        port: u16,
        timeout: Option<f64>,
        start_heartbeat: bool,
    ) -> Result<bool> {
        self.reject_isolated_runtime()?;
        let timeout_secs = match timeout {
            Some(value) => value,
            None => *sync::lock(&self.connect_timeout, "connect timeout")?,
        };

        // 建立连接并执行握手
        let mut tcp = TcpConnection::connect(ip, port, timeout_secs)?;
        utils::perform_handshake(&mut tcp)?;

        // 握手成功，复用现有连接池 (保持心跳线程引用有效)
        let server = (ip.to_string(), port);
        {
            let pool_guard = sync::lock(&self.pool, "connection pool handle")?;
            pool_guard.close_all(); // 关闭旧连接
            pool_guard.push(tcp, server.clone()); // 放入新连接
        }

        self.connected.store(true, Ordering::SeqCst);
        *sync::lock(&self.last_server, "last server")? = Some(server);

        // 清除缓存
        sync::lock(&self.count_cache, "security count cache")?.clear();
        sync::lock(&self.list_cache, "security list cache")?.clear();

        if start_heartbeat {
            self.start_heartbeat();
        }
        logi!("hq", "connected to {}:{}", ip, port);
        Ok(true)
    }

    /// 断开连接
    pub fn disconnect(&self) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: use checked loopback close; no legacy cleanup/reset.
            return;
        }
        self.stop_heartbeat();
        sync::lock_recover(&self.pool, "connection pool handle").close_all();
        self.connected.store(false, Ordering::SeqCst);
        logi!("hq", "disconnected");
    }

    /// 是否已连接
    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    /// 设置是否自动重试
    pub fn set_auto_retry(&self, enabled: bool) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: cannot enable an isolated retry path.
            return;
        }
        self.auto_retry.store(enabled, Ordering::SeqCst);
    }

    /// 设置缓存 TTL (秒)
    pub fn set_cache_ttl(&self, ttl_secs: u64) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: isolated runtime configuration stays immutable.
            return;
        }
        *sync::lock_recover(&self.cache_ttl, "cache TTL") = Duration::from_secs(ttl_secs);
    }

    /// 设置连接超时 (秒)
    pub fn set_connect_timeout(&self, timeout: f64) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: isolated runtime configuration stays immutable.
            return;
        }
        *sync::lock_recover(&self.connect_timeout, "connect timeout") = timeout;
    }

    /// 获取连接池状态
    pub fn pool_stats(&self) -> PoolStats {
        sync::lock_recover(&self.pool, "connection pool handle").stats()
    }

    /// 设置默认请求速率限制 (每秒请求数, 0=禁用)
    ///
    /// 默认 50 req/s。
    pub fn set_rate_limit(&self, rps: u32) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: isolated runtime configuration stays immutable.
            return;
        }
        self.rate_limiter.set_rps(rps);
    }

    /// 设置日K 级别速率限制 (每秒请求数, 0=禁用)
    ///
    /// 默认 15 req/s。影响: get_security_bars / get_index_bars (category >= 4)
    pub fn set_rate_limit_daily(&self, rps: u32) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: isolated runtime configuration stays immutable.
            return;
        }
        self.rate_limiter_daily.set_rps(rps);
    }

    /// 获取分时级别速率限制 (固定 10 req/s, 不可修改)
    pub fn rate_limit_minute(&self) -> u32 {
        10
    }

    // ================================================================
    // Heartbeat
    // ================================================================

    fn start_heartbeat(&self) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: no isolated worker may be spawned.
            return;
        }
        // Keep the stop signal and join handle paired throughout replacement.
        // Concurrent connects must not stop one worker and join another.
        let mut heartbeat = sync::lock_recover(&self.heartbeat, "heartbeat lifecycle");
        if let Some(previous) = heartbeat.take() {
            previous.stop();
        }
        let stop = Arc::new(AtomicBool::new(false));
        let pool = Arc::clone(&sync::lock_recover(&self.pool, "connection pool handle"));
        let connected = Arc::clone(&self.connected);
        let stop_clone = stop.clone();
        let last_server = Arc::clone(&self.last_server);
        let interval = Duration::from_secs_f64(DEFAULT_HEARTBEAT_INTERVAL);
        let connect_timeout = *sync::lock_recover(&self.connect_timeout, "connect timeout");

        let handle = std::thread::spawn(move || {
            while !stop_clone.load(Ordering::Relaxed) {
                // Stop wakes this wait immediately. Spurious wakeups must not
                // advance the existing heartbeat cadence.
                let next_tick = Instant::now() + interval;
                while !stop_clone.load(Ordering::Acquire) {
                    let Some(remaining) = next_tick.checked_duration_since(Instant::now()) else {
                        break;
                    };
                    if remaining.is_zero() {
                        break;
                    }
                    std::thread::park_timeout(remaining);
                }
                if stop_clone.load(Ordering::Relaxed) {
                    break;
                }

                // 尝试从池中借出连接做心跳
                let current_server = sync::lock_recover(&last_server, "last server")
                    .clone()
                    .unwrap_or_else(|| (PRIMARY_SERVERS[0].1.to_string(), PRIMARY_SERVERS[0].2));
                if let Ok(Some(mut guard)) = pool.try_borrow(&current_server) {
                    let alive = (|| -> bool {
                        let conn = guard.conn();
                        let mut packet = Vec::with_capacity(18);
                        packet.extend_from_slice(&[
                            0x0c, 0x0c, 0x18, 0x6c, 0x00, 0x01, 0x08, 0x00, 0x08, 0x00, 0x4e, 0x04,
                        ]);
                        packet.extend_from_slice(&0u16.to_le_bytes());
                        packet.extend_from_slice(&[0x75, 0xc7, 0x33, 0x01]);

                        if conn.send(&packet).is_err() {
                            return false;
                        }
                        let head = match conn.recv(RSP_HEADER_LEN) {
                            Ok(h) => h,
                            Err(_) => return false,
                        };
                        let header = match ResponseHeader::parse(&head) {
                            Ok(h) => h,
                            Err(_) => return false,
                        };
                        let zip_size = header.zip_size as usize;
                        let mut body = Vec::with_capacity(zip_size);
                        while body.len() < zip_size {
                            match conn.recv(zip_size - body.len()) {
                                Ok(chunk) => body.extend_from_slice(&chunk),
                                Err(_) => return false,
                            }
                        }
                        true
                    })();

                    if !alive {
                        // 心跳失败: 标记断线 + 关闭池中空闲连接
                        connected.store(false, Ordering::SeqCst);
                        pool.close_all();
                        logw!(
                            "hq",
                            "heartbeat failed, pool cleared, attempting reconnect..."
                        );

                        // 尝试重连到替代服务器 (跳过当前失败的服务器)
                        let mut reconnected = false;
                        let mut attempted = 0_usize;
                        let mut last_error: Option<String> = None;
                        for &(name, ip, port) in PRIMARY_SERVERS {
                            if ip == current_server.0 && port == current_server.1 {
                                continue; // 跳过当前失败的服务器
                            }
                            attempted += 1;
                            match TcpConnection::connect(ip, port, connect_timeout) {
                                Ok(mut tcp) => match utils::perform_handshake(&mut tcp) {
                                    Ok(()) => {
                                        let new_server = (ip.to_string(), port);
                                        pool.push(tcp, new_server.clone());
                                        *sync::lock_recover(&last_server, "last server") =
                                            Some(new_server);
                                        connected.store(true, Ordering::SeqCst);
                                        logi!("hq", "heartbeat reconnect to {} ({})", name, ip);
                                        reconnected = true;
                                        break;
                                    }
                                    Err(error) => {
                                        last_error =
                                            Some(format!("{ip}:{port} handshake: {error}"));
                                    }
                                },
                                Err(error) => {
                                    last_error = Some(format!("{ip}:{port} tcp: {error}"));
                                }
                            }
                        }
                        if !reconnected {
                            loge!(
                                "hq",
                                "heartbeat reconnect failed, all PRIMARY servers unreachable (attempted={attempted}, last_error={})",
                                last_error.as_deref().unwrap_or("none")
                            );
                        }
                    }
                }
            }
        });

        *heartbeat = Some(HeartbeatWorker { stop, handle });
        self.connected.store(true, Ordering::SeqCst);
    }

    fn stop_heartbeat(&self) {
        if let Some(worker) = sync::lock_recover(&self.heartbeat, "heartbeat lifecycle").take() {
            worker.stop();
        }
    }

    // ================================================================
    // Internal send/recv with retry
    // ================================================================

    /// 发送请求并接收响应 (默认限流)
    fn send_and_recv(&self, packet: &[u8]) -> Result<Vec<u8>> {
        self.send_and_recv_limited(packet, &self.rate_limiter)
    }

    /// 发送请求并接收响应 (指定限流器)
    fn send_and_recv_limited(&self, packet: &[u8], limiter: &RateLimiter) -> Result<Vec<u8>> {
        self.reject_isolated_runtime()?;
        if !self.connected.load(Ordering::SeqCst) && !self.auto_retry.load(Ordering::SeqCst) {
            return Err(ErrorCode::DISCONNECTED.err("client is not connected"));
        }

        // 限流
        limiter.wait();

        let mut failed_servers = Vec::new();

        // 第一次尝试
        match self.try_send_and_recv(packet) {
            Ok(body) => return Ok(body),
            Err(e) if !self.auto_retry.load(Ordering::SeqCst) => return Err(e),
            Err(_) => self.remember_last_server(&mut failed_servers),
        }

        // 重试
        for (i, &interval) in RETRY_INTERVALS.iter().enumerate() {
            logw!(
                "hq",
                "request failed, retry {}/{} in {:.1}s",
                i + 1,
                RETRY_INTERVALS.len(),
                interval
            );
            std::thread::sleep(Duration::from_secs_f64(interval));

            // The preceding request invalidated its transport. Rotate away
            // from that endpoint instead of reconnecting to the same server
            // and replaying every retry on an already-failing path.
            self.reconnect_to_another_server(&failed_servers);

            // 重试请求
            match self.try_send_and_recv(packet) {
                Ok(body) => return Ok(body),
                Err(_) => self.remember_last_server(&mut failed_servers),
            }
        }

        loge!(
            "hq",
            "retry exhausted after {} attempts",
            RETRY_INTERVALS.len() + 1
        );
        Err(crate::error_codes::ErrorCode::RETRY_EXHAUSTED
            .err(format!("{} attempts", RETRY_INTERVALS.len() + 1)))
    }

    /// 从连接池借出连接并执行请求
    fn try_send_and_recv(&self, packet: &[u8]) -> Result<Vec<u8>> {
        self.reject_isolated_runtime()?;
        let server = sync::lock(&self.last_server, "last server")?
            .clone()
            .unwrap_or_else(|| (PRIMARY_SERVERS[0].1.to_string(), PRIMARY_SERVERS[0].2));
        let pool = Arc::clone(&*sync::lock(&self.pool, "connection pool handle")?);
        let mut guard = pool.borrow(&server)?;

        let result = (|| {
            let conn = guard.conn();

            // Send
            conn.send(packet)?;

            // Read response header
            let head_buf = conn.recv(RSP_HEADER_LEN)?;
            let header = ResponseHeader::parse(&head_buf)?;

            // Read body
            let zip_size = header.zip_size as usize;
            let mut body_buf = Vec::with_capacity(zip_size);
            while body_buf.len() < zip_size {
                let remaining = zip_size - body_buf.len();
                let chunk = conn.recv(remaining)?;
                body_buf.extend_from_slice(&chunk);
            }

            if body_buf.is_empty() {
                return Err(ErrorCode::DISCONNECTED.err("empty response body"));
            }

            // Decompress if needed
            if header.zip_size != header.unzip_size {
                utils::decompress_zlib_exact(&body_buf, header.unzip_size)
            } else {
                Ok(body_buf)
            }
        })();
        if result.is_err() {
            guard.discard();
            self.connected.store(false, Ordering::SeqCst);
        }
        result
    }

    fn remember_last_server(&self, failed_servers: &mut Vec<(String, u16)>) {
        if let Some(server) = sync::lock_recover(&self.last_server, "last server").clone() {
            if !failed_servers.contains(&server) {
                failed_servers.push(server);
            }
        }
    }

    /// 发送原始包并接收响应 (公共方法，供扩展模块使用)
    ///
    /// # 参数
    /// * `packet` - 原始请求包
    ///
    /// # 返回
    /// 响应体数据
    ///
    /// # 示例
    ///
    /// ```no_run
    /// use magic_tdx_rs::TdxHqClient;
    ///
    /// # fn example() -> Result<(), Box<dyn std::error::Error>> {
    /// let client = TdxHqClient::new();
    /// client.connect_to_any(None)?;
    ///
    /// // 发送自定义请求
    /// let custom_packet = Vec::<u8>::new();
    /// let response = client.send_raw_and_recv(&custom_packet)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn send_raw_and_recv(&self, packet: &[u8]) -> Result<Vec<u8>> {
        self.reject_isolated_runtime()?;
        self.send_and_recv(packet)
    }

    // ================================================================
    // API Methods
    // ================================================================

    /// 获取K线数据
    ///
    /// `fq`: 复权类型, 0=未复权 1=前复权(默认) 2=后复权
    /// (v0.4.1: fq>0 时自动获取除权信息并客户端侧计算复权)
    ///
    /// ## 空响应自动重试 (v0.6.7)
    ///
    /// 当请求日K线 (category >= 4) 返回空数据时，自动尝试切换服务器重试。
    /// 这解决了部分服务器 (如海通、广发) 握手正常但 K 线返回空的问题。
    /// 最多重试 2 次 (共 3 次请求)，确保单台服务器故障不影响数据获取。
    pub fn get_security_bars(
        &self,
        category: u8,
        market: u8,
        code: &str,
        start: u32,
        count: u16,
        fq: u8,
    ) -> Result<Vec<SecurityBar>> {
        self.reject_isolated_runtime()?;
        self.check_not_block_code(code)?;

        // 日K线空响应自动重试 (仅对日K及以上周期，分钟线不重试)
        let should_retry_empty = category >= 4;
        // 服务器谎报行数 (声明 N 行却一个字节都不给) 是服务器故障, 与周期无关,
        // 所以每个周期都要换台。服务器故障与普通空响应是两个独立预算:
        // 前者最多追 8 台, 后者最多 3 次; 不能把日线的空响应预算当成故障预算。
        let max_attempts = SERVER_FAULT_ATTEMPTS;

        let mut bars = Vec::new();
        let mut retry_count = 0;
        let mut empty_count = 0;
        let mut faulty_servers: Vec<(String, u16)> = Vec::new();

        for attempt in 0..max_attempts {
            let packet =
                utils::build_security_bars_packet(category, market, code, start, count, fq);
            let body = self.send_and_recv_limited(&packet, &self.rate_limiter_daily)?;

            // 谎报行数的服务器: 换台, 而不是把 E2103 抛给调用方。见
            // utils::declares_rows_without_payload 对 2026-09-23 实测的记录。
            if utils::declares_rows_without_payload(&body) {
                let declared = if body.len() >= 2 {
                    u16::from_le_bytes([body[0], body[1]])
                } else {
                    0
                };
                let current = self.connected_server();
                if let Some((ref ip, port)) = current {
                    self.block_server(ip, port);
                    if !faulty_servers.iter().any(|(i, p)| i == ip && *p == port) {
                        faulty_servers.push((ip.clone(), port));
                    }
                }
                retry_count += 1;

                if attempt + 1 == max_attempts {
                    logw!(
                        "hq",
                        "all {} attempts hit servers that declared rows and delivered none for {}",
                        max_attempts,
                        code
                    );
                    // 保留显式失败, 不用空结果掩盖
                    return Err(ErrorCode::RESPONSE_LENGTH_MISMATCH.err(format!(
                        "server {current:?} declared {declared} rows and delivered no row bytes for {code}"
                    )));
                }

                logw!(
                    "hq",
                    "attempt {}/{}: server {current:?} declared {} rows and delivered no row bytes for {}; blocking and switching",
                    attempt + 1,
                    max_attempts,
                    declared,
                    code
                );
                self.reconnect_to_another_server(&faulty_servers);
                continue;
            }

            let parsed = parse_security_bars(&body, category)?;

            if !parsed.is_empty() || !should_retry_empty {
                bars = parsed;
                break;
            }

            // 空响应，尝试切换服务器 (debug 级别，减少噪音)
            retry_count += 1;
            empty_count += 1;
            logd!(
                "hq",
                "attempt {}/{}: empty K-line for {}, switching server",
                empty_count,
                EMPTY_RETRY_ATTEMPTS,
                code
            );

            if empty_count >= EMPTY_RETRY_ATTEMPTS {
                break;
            }
            self.reconnect_to_another_server(&[]);
        }

        // 仅在所有重试都失败时输出警告
        if bars.is_empty() && should_retry_empty && empty_count > 0 {
            logw!(
                "hq",
                "all {} attempts returned empty K-line for {}",
                empty_count,
                code
            );
        } else if retry_count > 0 && !bars.is_empty() {
            // 重试成功，输出信息级别
            logi!(
                "hq",
                "got {} bars for {} after {} server switch(es)",
                bars.len(),
                code,
                retry_count
            );
        }

        // 客户端侧复权计算 (v0.4.2)
        if fq != 0 && !bars.is_empty() {
            if let Ok(xdxr) = self.get_xdxr_info(market, code) {
                use crate::protocol::adjuster::{adjust_security_bars, FqType};
                let fq_enum = match fq {
                    2 => FqType::Hfq,
                    _ => FqType::Qfq,
                };
                let context =
                    self.fetch_context_bars_for_adjust(category, market, code, &bars, &xdxr);
                adjust_security_bars(&mut bars, &context, &xdxr, fq_enum);
            }
        }

        Ok(bars)
    }

    /// 尝试切换到另一台服务器
    ///
    /// 遍历自定义、PRIMARY 和 ALL_KNOWN 候选，跳过当前服务器、同一请求已失败的
    /// 服务器和黑名单，连接到第一台可用的。
    fn reconnect_to_another_server(&self, failed_servers: &[(String, u16)]) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: no candidate selection or reconnect.
            return;
        }
        let current = sync::lock_recover(&self.last_server, "last server").clone();
        let mut attempted = 0_usize;
        let mut last_error: Option<String> = None;

        for (ip, port) in self.reconnect_candidates() {
            // 跳过当前服务器
            if let Some((ref cur_ip, cur_port)) = current {
                if &ip == cur_ip && port == cur_port {
                    continue;
                }
            }

            if failed_servers
                .iter()
                .any(|(failed_ip, failed_port)| ip == *failed_ip && port == *failed_port)
            {
                continue;
            }

            // 跳过黑名单服务器
            if self.is_server_blocked(&ip, port) {
                continue;
            }

            attempted += 1;
            match self.connect_internal(&ip, port, Some(CONNECT_TIMEOUT), false) {
                Ok(_) => {
                    logi!("hq", "switched to server {}:{}", ip, port);
                    return;
                }
                Err(error) => last_error = Some(format!("{ip}:{port}: {error}")),
            }
        }

        logw!(
            "hq",
            "no alternative server available (attempted={attempted}, last_error={})",
            last_error.as_deref().unwrap_or("none")
        );
    }

    fn reconnect_candidates(&self) -> Vec<(String, u16)> {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: never expose legacy discovery as isolated candidates.
            return Vec::new();
        }
        let mut candidates = Vec::new();
        let mut push_unique = |ip: &str, port: u16| {
            let candidate = (ip.to_owned(), port);
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        };
        {
            let custom = sync::lock_recover(&self.server_list, "server list");
            for (_, ip, port) in custom.iter() {
                push_unique(ip, *port);
            }
        }
        for &(_, ip, port) in PRIMARY_SERVERS {
            push_unique(ip, port);
        }
        for &(_, ip, port) in ALL_KNOWN_SERVERS {
            push_unique(ip, port);
        }
        candidates
    }

    /// 为复权计算获取额外的历史 K 线上下文
    ///
    /// 当除权除息事件早于请求的 K 线数据范围时,
    /// 需要额外的历史数据来计算这些早期事件的复权因子。
    /// 为复权计算获取历史 K 线上下文
    fn fetch_context_bars_for_adjust(
        &self,
        category: u8,
        market: u8,
        code: &str,
        bars: &[SecurityBar],
        xdxr: &[XdXrInfo],
    ) -> Vec<SecurityBar> {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: public Result query refuses before this helper.
            return Vec::new();
        }
        utils::fetch_context_bars_for_adjust_with_tier(
            |pkt| self.send_and_recv(pkt),
            category,
            market,
            code,
            bars,
            xdxr,
            self.fq_context_tier(),
        )
    }

    /// 设置复权上下文数据量档位
    ///
    /// 控制复权计算时拉取的历史 K 线数量:
    /// - `Low`: 约 10 年 (2400 根)
    /// - `Mid`: 约 20 年 (4800 根, 默认)
    /// - `High`: 约 30 年 (7200 根)
    pub fn set_fq_context_tier(&self, tier: utils::FqContextTier) {
        if self.isolation.is_some() {
            // NOT IMPLEMENTED: isolated runtime configuration stays immutable.
            return;
        }
        let val: u8 = match tier {
            utils::FqContextTier::Low => 0,
            utils::FqContextTier::Mid => 1,
            utils::FqContextTier::High => 2,
        };
        self.fq_context_tier.store(val, Ordering::SeqCst);
    }

    /// 获取当前复权上下文档位
    pub fn fq_context_tier(&self) -> utils::FqContextTier {
        let val = self.fq_context_tier.load(Ordering::SeqCst);
        match val {
            0 => utils::FqContextTier::Low,
            2 => utils::FqContextTier::High,
            _ => utils::FqContextTier::Mid,
        }
    }

    /// 获取复权因子计算所需的上下文数据 (追溯到上市)
    ///
    /// 与 `fetch_context_bars_for_adjust` 类似，但会持续拉取直到:
    /// 1. 覆盖所有 XDXR 事件，或
    /// 2. 达到最大页数限制 (30 页 = 24000 根 ≈ 96 年)
    ///
    /// 用于 `calc_fq_factors` 接口，确保因子计算的完整性。
    pub fn fetch_context_for_factors(
        &self,
        category: u8,
        market: u8,
        code: &str,
        bars: &[SecurityBar],
        xdxr: &[XdXrInfo],
    ) -> Result<Vec<SecurityBar>> {
        self.reject_isolated_runtime()?;
        if bars.is_empty() || xdxr.is_empty() {
            return Ok(Vec::new());
        }

        // 找到最早的除权事件
        let earliest_event = xdxr
            .iter()
            .filter(|x| x.category == 1)
            .map(|x| x.year * 10000 + x.month * 100 + x.day)
            .min();

        let Some(ee_date) = earliest_event else {
            return Ok(Vec::new());
        };

        // 检查是否需要上下文
        let first_bar_date = bars[0].year * 10000 + bars[0].month * 100 + bars[0].day;

        if first_bar_date <= ee_date {
            return Ok(Vec::new());
        }

        // 持续拉取直到覆盖最早事件或达到上限 (30 页)
        let max_per_page = MAX_KLINE_COUNT as u32;
        let max_pages = 30u32; // 约 96 年，足够覆盖任何 A 股上市时间
        let mut context = Vec::new();
        let mut offset = max_per_page;

        for _page in 0..max_pages {
            let pkt = utils::build_security_bars_packet(
                category,
                market,
                code,
                offset,
                MAX_KLINE_COUNT,
                0,
            );
            let body = match self.send_and_recv(&pkt) {
                Ok(b) => b,
                Err(_) => break,
            };
            let batch = match parse_security_bars(&body, category) {
                Ok(b) => b,
                Err(_) => break,
            };
            if batch.is_empty() {
                break;
            }

            let batch_first_date =
                batch[0].year as u32 * 10000 + batch[0].month as u32 * 100 + batch[0].day as u32;

            let len_before = context.len();
            context.splice(0..0, batch);

            // 找到覆盖最早事件的数据就停止
            if batch_first_date <= ee_date {
                break;
            }

            offset += max_per_page;
            if context.len() == len_before {
                break;
            }
        }

        Ok(context)
    }

    /// 获取K线数据 (自动分页)
    ///
    /// 当 count > MAX_KLINE_COUNT 时自动分页请求并合并结果
    pub fn get_security_bars_all(
        &self,
        category: u8,
        market: u8,
        code: &str,
        count: u16,
        fq: u8,
    ) -> Result<Vec<SecurityBar>> {
        self.reject_isolated_runtime()?;
        let mut all_bars = Vec::new();
        let mut offset = 0u32;
        let mut remaining = count;

        while remaining > 0 {
            let batch = remaining.min(MAX_KLINE_COUNT);
            let bars = self.get_security_bars(category, market, code, offset, batch, fq)?;
            if bars.is_empty() {
                break;
            }
            let fetched = bars.len() as u16;
            // TDX 返回升序(oldest→newest)，翻页是更早数据，prepend 保持整体升序
            all_bars.splice(0..0, bars);
            remaining = remaining.saturating_sub(fetched);
            offset += fetched as u32;

            if fetched < batch {
                break; // 没有更多数据
            }
        }

        Ok(all_bars)
    }

    /// 获取指数K线
    ///
    /// `fq`: 复权类型, 0=未复权 1=前复权(默认) 2=后复权
    /// 获取指数K线 — 指数不存在复权概念，fq 参数保留接口一致性但不生效
    pub fn get_index_bars(
        &self,
        category: u8,
        market: u8,
        code: &str,
        start: u32,
        count: u16,
        fq: u8,
    ) -> Result<Vec<IndexBar>> {
        self.reject_isolated_runtime()?;
        self.check_not_block_code(code)?;
        let _ = fq; // 指数不复权，强制 fq=0 发送

        // 日K线空响应自动重试 (与 get_security_bars 一致)
        let should_retry_empty = category >= 4;
        let max_retry = if should_retry_empty { 3 } else { 1 };

        let mut bars = Vec::new();
        let mut retry_count = 0;

        for attempt in 0..max_retry {
            let packet = utils::build_index_bars_packet(category, market, code, start, count, 0);
            let body = self.send_and_recv_limited(&packet, &self.rate_limiter_daily)?;
            let parsed = parse_index_bars(&body, category)?;

            if !parsed.is_empty() || !should_retry_empty {
                bars = parsed;
                break;
            }

            retry_count += 1;
            logd!(
                "hq",
                "attempt {}/{}: empty index K-line for {}, switching server",
                attempt + 1,
                max_retry,
                code
            );

            if attempt < max_retry - 1 {
                self.reconnect_to_another_server(&[]);
            }
        }

        if bars.is_empty() && should_retry_empty && retry_count > 0 {
            logw!(
                "hq",
                "all {} attempts returned empty index K-line for {}",
                max_retry,
                code
            );
        } else if retry_count > 0 && !bars.is_empty() {
            logi!(
                "hq",
                "got {} index bars for {} after {} server switch(es)",
                bars.len(),
                code,
                retry_count
            );
        }

        Ok(bars)
    }

    /// 获取指数K线 (自动分页)
    pub fn get_index_bars_all(
        &self,
        category: u8,
        market: u8,
        code: &str,
        count: u16,
        fq: u8,
    ) -> Result<Vec<IndexBar>> {
        self.reject_isolated_runtime()?;
        let mut all_bars = Vec::new();
        let mut offset = 0u32;
        let mut remaining = count;

        while remaining > 0 {
            let batch = remaining.min(MAX_KLINE_COUNT);
            let bars = self.get_index_bars(category, market, code, offset, batch, fq)?;
            if bars.is_empty() {
                break;
            }
            let fetched = bars.len() as u16;
            // TDX 返回升序(oldest→newest)，翻页是更早数据，prepend 保持整体升序
            all_bars.splice(0..0, bars);
            remaining = remaining.saturating_sub(fetched);
            offset += fetched as u32;

            if fetched < batch {
                break;
            }
        }

        Ok(all_bars)
    }

    /// 获取实时行情
    ///
    /// 单次查询上限 60 只 (TDX 服务端硬限制)，超出自动截断并打印警告。
    /// 如需查询更多，请自行分组调用后合并结果。
    pub fn get_security_quotes(&self, all_stock: &[(u8, &str)]) -> Result<Vec<SecurityQuote>> {
        #[cfg(feature = "test-support")]
        if let Some(scope) = &self.isolation {
            return self.get_security_quotes_isolated(scope, all_stock);
        }
        self.reject_isolated_runtime()?;
        // 服务端上限截断
        let all_stock = if all_stock.len() > MAX_QUOTES_COUNT {
            logw!(
                "hq",
                "批量行情查询超过上限 {}/{}，自动截断。请自行分组调用。",
                all_stock.len(),
                MAX_QUOTES_COUNT
            );
            &all_stock[..MAX_QUOTES_COUNT]
        } else {
            all_stock
        };
        // 检查是否有板块代码
        for &(_, code) in all_stock {
            self.check_not_block_code(code)?;
        }
        let stock_len = all_stock.len() as u16;
        let pkgdatalen = (stock_len as u32) * 7 + 12;

        let mut packet = Vec::with_capacity(26 + stock_len as usize * 7);
        packet.extend_from_slice(&0x010Cu16.to_le_bytes());
        packet.extend_from_slice(&0x02006320u32.to_le_bytes());
        packet.extend_from_slice(&(pkgdatalen as u16).to_le_bytes());
        packet.extend_from_slice(&(pkgdatalen as u16).to_le_bytes());
        packet.extend_from_slice(&CMD_SECURITY_QUOTES.to_le_bytes());
        packet.extend_from_slice(&0u32.to_le_bytes());
        packet.extend_from_slice(&0u16.to_le_bytes());
        packet.extend_from_slice(&stock_len.to_le_bytes());
        for &(market, code) in all_stock {
            packet.push(market);
            packet.extend_from_slice(&utils::code_bytes(code));
        }

        let body = self.send_and_recv(&packet)?;
        parse_security_quotes(&body)
    }

    /// 获取证券列表 (带缓存)
    pub fn get_security_list(&self, market: u8, start: u16) -> Result<Vec<SecurityInfo>> {
        self.reject_isolated_runtime()?;
        if start == 0 {
            let cache = sync::lock(&self.list_cache, "security list cache")?;
            if let Some(entry) = cache.get(&market) {
                if Instant::now() < entry.expires_at {
                    return Ok(entry.data.clone());
                }
            }
            drop(cache);

            let mut packet = Vec::with_capacity(16);
            packet.extend_from_slice(&[
                0x0c, 0x01, 0x18, 0x64, 0x01, 0x01, 0x06, 0x00, 0x06, 0x00, 0x50, 0x04,
            ]);
            packet.extend_from_slice(&(market as u16).to_le_bytes());
            packet.extend_from_slice(&start.to_le_bytes());

            let body = self.send_and_recv(&packet)?;
            let result = parse_security_list(&body)?;

            let mut cache = sync::lock(&self.list_cache, "security list cache")?;
            let ttl = *sync::lock(&self.cache_ttl, "cache TTL")?;
            cache.insert(
                market,
                CacheEntry {
                    data: result.clone(),
                    expires_at: Instant::now() + ttl,
                },
            );
            return Ok(result);
        }

        let mut packet = Vec::with_capacity(16);
        packet.extend_from_slice(&[
            0x0c, 0x01, 0x18, 0x64, 0x01, 0x01, 0x06, 0x00, 0x06, 0x00, 0x50, 0x04,
        ]);
        packet.extend_from_slice(&(market as u16).to_le_bytes());
        packet.extend_from_slice(&start.to_le_bytes());

        let body = self.send_and_recv(&packet)?;
        parse_security_list(&body)
    }

    /// 获取证券数量 (带缓存)
    pub fn get_security_count(&self, market: u8) -> Result<u16> {
        self.reject_isolated_runtime()?;
        let cache = sync::lock(&self.count_cache, "security count cache")?;
        if let Some(entry) = cache.get(&market) {
            if Instant::now() < entry.expires_at {
                return Ok(entry.data);
            }
        }
        drop(cache);

        let mut packet = Vec::with_capacity(18);
        packet.extend_from_slice(&[
            0x0c, 0x0c, 0x18, 0x6c, 0x00, 0x01, 0x08, 0x00, 0x08, 0x00, 0x4e, 0x04,
        ]);
        packet.extend_from_slice(&(market as u16).to_le_bytes());
        packet.extend_from_slice(&[0x75, 0xc7, 0x33, 0x01]);

        let body = self.send_and_recv(&packet)?;
        let count = parse_security_count(&body)?;

        let mut cache = sync::lock(&self.count_cache, "security count cache")?;
        let ttl = *sync::lock(&self.cache_ttl, "cache TTL")?;
        cache.insert(
            market,
            CacheEntry {
                data: count,
                expires_at: Instant::now() + ttl,
            },
        );
        Ok(count)
    }

    /// 获取当日分时数据
    ///
    /// 内部委托给历史分时 API (传入今日日期)，避免实时分时 API (0x051d)
    /// 的价格编码异常（基金类价格 1000x 偏高）。
    pub fn get_minute_time_data(&self, market: u8, code: &str) -> Result<Vec<MinuteTimePrice>> {
        self.reject_isolated_runtime()?;
        let today = utils::today_yyyymmdd();
        self.get_history_minute_time_data(market, code, today)
    }

    /// 获取历史分时数据
    pub fn get_history_minute_time_data(
        &self,
        market: u8,
        code: &str,
        date: u32,
    ) -> Result<Vec<MinuteTimePrice>> {
        self.reject_isolated_runtime()?;
        let code_buf = utils::code_bytes(code);
        let mut packet = Vec::with_capacity(23);
        packet.extend_from_slice(&[
            0x0c, 0x01, 0x30, 0x00, 0x01, 0x01, 0x0d, 0x00, 0x0d, 0x00, 0xb4, 0x0f,
        ]);
        packet.extend_from_slice(&date.to_le_bytes());
        packet.push(market);
        packet.extend_from_slice(&code_buf);

        let body = self.send_and_recv_limited(&packet, &self.rate_limiter_minute)?;
        parse_history_minute_time_data(&body, market, code)
    }

    /// 获取逐笔成交
    pub fn get_transaction_data(
        &self,
        market: u8,
        code: &str,
        start: u16,
        count: u16,
    ) -> Result<Vec<TickData>> {
        self.reject_isolated_runtime()?;
        let code_buf = utils::code_bytes(code);
        let mut packet = Vec::with_capacity(24);
        packet.extend_from_slice(&[
            0x0c, 0x17, 0x08, 0x01, 0x01, 0x01, 0x0e, 0x00, 0x0e, 0x00, 0xc5, 0x0f,
        ]);
        packet.extend_from_slice(&(market as u16).to_le_bytes());
        packet.extend_from_slice(&code_buf);
        packet.extend_from_slice(&start.to_le_bytes());
        packet.extend_from_slice(&count.to_le_bytes());

        let body = self.send_and_recv_limited(&packet, &self.rate_limiter_minute)?;
        let coefficient = get_security_coefficient(market, code);
        parse_transaction_data_with_coefficient(&body, coefficient)
    }

    /// 获取历史逐笔成交
    pub fn get_history_transaction_data(
        &self,
        market: u8,
        code: &str,
        start: u16,
        count: u16,
        date: u32,
    ) -> Result<Vec<TickData>> {
        self.reject_isolated_runtime()?;
        let code_buf = utils::code_bytes(code);
        let mut packet = Vec::with_capacity(28);
        packet.extend_from_slice(&[
            0x0c, 0x01, 0x30, 0x01, 0x00, 0x01, 0x12, 0x00, 0x12, 0x00, 0xb5, 0x0f,
        ]);
        packet.extend_from_slice(&date.to_le_bytes());
        packet.extend_from_slice(&(market as u16).to_le_bytes());
        packet.extend_from_slice(&code_buf);
        packet.extend_from_slice(&start.to_le_bytes());
        packet.extend_from_slice(&count.to_le_bytes());

        let body = self.send_and_recv_limited(&packet, &self.rate_limiter_minute)?;
        let coefficient = get_security_coefficient(market, code);
        parse_history_transaction_data_with_coefficient(&body, coefficient)
    }

    /// 获取财务信息
    pub fn get_finance_info(&self, market: u8, code: &str) -> Result<FinanceInfo> {
        self.reject_isolated_runtime()?;
        let code_buf = utils::code_bytes(code);
        let mut packet = Vec::with_capacity(21);
        packet.extend_from_slice(&[
            0x0c, 0x1f, 0x18, 0x76, 0x00, 0x01, 0x0b, 0x00, 0x0b, 0x00, 0x10, 0x00, 0x01, 0x00,
        ]);
        packet.push(market);
        packet.extend_from_slice(&code_buf);

        let body = self.send_and_recv(&packet)?;
        parse_finance_info(&body, market, code)
    }

    /// 获取除权除息
    pub fn get_xdxr_info(&self, market: u8, code: &str) -> Result<Vec<XdXrInfo>> {
        self.reject_isolated_runtime()?;
        let code_buf = utils::code_bytes(code);
        let mut packet = Vec::with_capacity(21);
        packet.extend_from_slice(&[
            0x0c, 0x1f, 0x18, 0x76, 0x00, 0x01, 0x0b, 0x00, 0x0b, 0x00, 0x0f, 0x00, 0x01, 0x00,
        ]);
        packet.push(market);
        packet.extend_from_slice(&code_buf);

        let body = self.send_and_recv(&packet)?;
        parse_xdxr_info_for(&body, market, code)
    }

    /// 获取板块元数据
    pub fn get_block_info_meta(&self, block_file: &str) -> Result<BlockInfoMeta> {
        self.reject_isolated_runtime()?;
        let mut name_buf = [0u8; 40];
        let bytes = block_file.as_bytes();
        let len = bytes.len().min(40);
        name_buf[..len].copy_from_slice(&bytes[..len]);

        let mut packet = Vec::with_capacity(52);
        packet.extend_from_slice(&[
            0x0C, 0x39, 0x18, 0x69, 0x00, 0x01, 0x2A, 0x00, 0x2A, 0x00, 0xC5, 0x02,
        ]);
        packet.extend_from_slice(&name_buf);

        let body = self.send_and_recv(&packet)?;
        parse_block_info_meta(&body)
    }

    /// 获取板块数据
    pub fn get_block_info(&self, block_file: &str, start: u32, size: u32) -> Result<Vec<u8>> {
        self.reject_isolated_runtime()?;
        let mut name_buf = [0u8; 100];
        let bytes = block_file.as_bytes();
        let len = bytes.len().min(100);
        name_buf[..len].copy_from_slice(&bytes[..len]);

        let mut packet = Vec::with_capacity(120);
        packet.extend_from_slice(&[
            0x0c, 0x37, 0x18, 0x6a, 0x00, 0x01, 0x6e, 0x00, 0x6e, 0x00, 0xb9, 0x06,
        ]);
        packet.extend_from_slice(&start.to_le_bytes());
        packet.extend_from_slice(&size.to_le_bytes());
        packet.extend_from_slice(&name_buf);

        let body = self.send_and_recv(&packet)?;
        parse_block_info(&body)
    }

    /// 获取并解析板块信息
    pub fn get_and_parse_block_info(
        &self,
        block_file: &str,
    ) -> Result<Vec<crate::reader::block::BlockRecord>> {
        self.reject_isolated_runtime()?;
        let meta = self.get_block_info_meta(block_file)?;
        let chunk_size: u32 = 0x7530;
        let mut all_data = Vec::new();
        let mut offset = 0u32;

        while offset < meta.size {
            let read_size = chunk_size.min(meta.size - offset);
            let chunk = self.get_block_info(block_file, offset, read_size)?;
            all_data.extend_from_slice(&chunk);
            offset += read_size;
        }

        crate::reader::block::parse_block(&all_data)
    }
}

#[cfg(feature = "test-support")]
impl TdxHqClient {
    // Verbatim production quote encoder copy; the legacy body is unchanged.
    fn security_quotes_packet(all_stock: &[(u8, &str)]) -> Vec<u8> {
        let stock_len = all_stock.len() as u16;
        let pkgdatalen = (stock_len as u32) * 7 + 12;

        let mut packet = Vec::with_capacity(26 + stock_len as usize * 7);
        packet.extend_from_slice(&0x010Cu16.to_le_bytes());
        packet.extend_from_slice(&0x02006320u32.to_le_bytes());
        packet.extend_from_slice(&(pkgdatalen as u16).to_le_bytes());
        packet.extend_from_slice(&(pkgdatalen as u16).to_le_bytes());
        packet.extend_from_slice(&CMD_SECURITY_QUOTES.to_le_bytes());
        packet.extend_from_slice(&0u32.to_le_bytes());
        packet.extend_from_slice(&0u16.to_le_bytes());
        packet.extend_from_slice(&stock_len.to_le_bytes());
        for &(market, code) in all_stock {
            packet.push(market);
            packet.extend_from_slice(&utils::code_bytes(code));
        }

        packet
    }

    // Exact production framing/decompression body; no retry or pool ownership here.
    fn exchange_packet(conn: &mut TcpConnection, packet: &[u8]) -> Result<Vec<u8>> {
        // Send
        conn.send(packet)?;

        // Read response header
        let head_buf = conn.recv(RSP_HEADER_LEN)?;
        let header = ResponseHeader::parse(&head_buf)?;

        // Read body
        let zip_size = header.zip_size as usize;
        let mut body_buf = Vec::with_capacity(zip_size);
        while body_buf.len() < zip_size {
            let remaining = zip_size - body_buf.len();
            let chunk = conn.recv(remaining)?;
            body_buf.extend_from_slice(&chunk);
        }

        if body_buf.is_empty() {
            return Err(ErrorCode::DISCONNECTED.err("empty response body"));
        }

        // Decompress if needed
        if header.zip_size != header.unzip_size {
            utils::decompress_zlib_exact(&body_buf, header.unzip_size)
        } else {
            Ok(body_buf)
        }
    }
}

#[cfg(feature = "test-support")]
impl TdxHqClient {
    fn get_security_quotes_isolated(
        &self,
        scope: &Arc<IsolationScope>,
        all_stock: &[(u8, &str)],
    ) -> Result<Vec<SecurityQuote>> {
        let permit = scope.begin_query()?;
        // Public Core/adapter normally enforces this; the retained Hq alias also
        // cannot silently truncate or submit an empty isolated request.
        if !(1..=MAX_QUOTES_COUNT).contains(&all_stock.len()) {
            return Err(TdxError::InvalidData(
                "isolated quote request must contain 1..=60 instruments".into(),
            ));
        }
        for &(_, code) in all_stock {
            self.check_not_block_code(code)?;
        }
        self.rate_limiter.wait_isolated_quote(&permit)?;
        self.isolated_no_worker(permit.deadline)?;
        let packet = Self::security_quotes_packet(all_stock);
        let pool = {
            let handle = self.isolated_pool_handle(scope, permit.deadline)?;
            Arc::clone(&handle)
        };
        let mut lease = pool.borrow_isolated_quote(permit)?;
        let result: Result<Vec<SecurityQuote>> = (|| {
            let body = Self::exchange_packet(lease.conn()?, &packet)?;
            lease.remaining()?;
            let quotes = parse_security_quotes(&body)?;
            lease.remaining()?;
            Ok(quotes)
        })();
        let settled = lease.finish(result.is_ok());
        match (result, settled) {
            (Ok(quotes), Ok(true)) => Ok(quotes),
            (Ok(_), Ok(false)) => {
                self.connected.store(false, Ordering::SeqCst);
                Err(TdxError::Disconnected)
            }
            (Err(error), Ok(_)) => {
                self.connected.store(false, Ordering::SeqCst);
                Err(error)
            }
            (result, Err(cleanup)) => {
                self.connected.store(false, Ordering::SeqCst);
                Err(TdxError::Connection(format!(
                    "isolated quote: {result:?}; cleanup: {cleanup}"
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{ErrorKind, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Barrier;

    fn write_test_response(stream: &mut TcpStream) {
        let mut response = [0_u8; RSP_HEADER_LEN + 1];
        response[12..14].copy_from_slice(&1_u16.to_le_bytes());
        response[14..16].copy_from_slice(&1_u16.to_le_bytes());
        response[RSP_HEADER_LEN] = 7;
        stream.write_all(&response).unwrap();
    }

    fn accept_before(
        listener: &TcpListener,
        deadline: Instant,
    ) -> Option<(TcpStream, std::net::SocketAddr)> {
        loop {
            match listener.accept() {
                Ok(connection) => return Some(connection),
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return None;
                    }
                    std::thread::yield_now();
                }
                Err(error) => panic!("loopback accept failed: {error}"),
            }
        }
    }

    #[derive(Clone, Copy)]
    enum ProbeFailure {
        Handshake,
        Send,
        HeaderRead,
        HeaderParse,
        BodyRead,
    }

    struct FakeProbeSession {
        failure: Option<ProbeFailure>,
        reads: usize,
    }

    impl FakeProbeSession {
        fn new(failure: Option<ProbeFailure>) -> Self {
            Self { failure, reads: 0 }
        }
    }

    impl ProbeSession for FakeProbeSession {
        fn handshake(&mut self) -> Result<()> {
            if matches!(self.failure, Some(ProbeFailure::Handshake)) {
                Err(TdxError::SetupFailed("fixture handshake".into()))
            } else {
                Ok(())
            }
        }

        fn send(&mut self, _packet: &[u8]) -> Result<()> {
            if matches!(self.failure, Some(ProbeFailure::Send)) {
                Err(TdxError::Connection("fixture send".into()))
            } else {
                Ok(())
            }
        }

        fn recv(&mut self, _len: usize) -> Result<Vec<u8>> {
            let read = self.reads;
            self.reads += 1;
            if read == 0 {
                if matches!(self.failure, Some(ProbeFailure::HeaderRead)) {
                    return Err(TdxError::Connection("fixture header read".into()));
                }
                if matches!(self.failure, Some(ProbeFailure::HeaderParse)) {
                    return Ok(vec![0; RSP_HEADER_LEN - 1]);
                }
                let mut header = vec![0; RSP_HEADER_LEN];
                header[12..14].copy_from_slice(&3u16.to_le_bytes());
                header[14..16].copy_from_slice(&3u16.to_le_bytes());
                Ok(header)
            } else if matches!(self.failure, Some(ProbeFailure::BodyRead)) {
                Err(TdxError::Connection("fixture body read".into()))
            } else {
                Ok(vec![1, 2, 3])
            }
        }
    }

    #[test]
    fn probe_one_propagates_every_connection_stage_failure() {
        assert!(probe_one(|| {
            Err::<FakeProbeSession, _>(TdxError::Connection("fixture connect".into()))
        })
        .is_err());
        for failure in [
            ProbeFailure::Handshake,
            ProbeFailure::Send,
            ProbeFailure::HeaderRead,
            ProbeFailure::HeaderParse,
            ProbeFailure::BodyRead,
        ] {
            assert!(probe_one(|| Ok(FakeProbeSession::new(Some(failure)))).is_err());
        }
    }

    #[test]
    fn probe_one_returns_all_three_non_negative_latencies() {
        let (tcp_ms, handshake_ms, api_ms) = probe_one(|| Ok(FakeProbeSession::new(None))).unwrap();
        assert!(tcp_ms >= 0.0);
        assert!(handshake_ms >= 0.0);
        assert!(api_ms >= 0.0);
    }

    #[test]
    fn blocking_pool_allows_two_in_flight_requests() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();

        let server = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(2);
            let (mut first, _) =
                accept_before(&listener, deadline).expect("first request must connect");
            first.set_nonblocking(false).unwrap();
            first
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut packet = [0_u8; 1];
            first.read_exact(&mut packet).unwrap();

            let second_before_first_response =
                accept_before(&listener, Instant::now() + Duration::from_secs(2));
            if let Some((mut second, _)) = second_before_first_response {
                second.set_nonblocking(false).unwrap();
                second
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                second.read_exact(&mut packet).unwrap();
                write_test_response(&mut first);
                write_test_response(&mut second);
                true
            } else {
                write_test_response(&mut first);
                first.read_exact(&mut packet).unwrap();
                write_test_response(&mut first);
                false
            }
        });

        let client = TdxHqClient::new();
        client.set_auto_retry(false);
        client.set_rate_limit(0);
        client.set_rate_limit_daily(0);
        client.rate_limiter_minute.set_rps(0);
        client.connected.store(true, Ordering::SeqCst);
        *sync::lock(&client.last_server, "test last server").unwrap() =
            Some((address.ip().to_string(), address.port()));
        let config = PoolConfig {
            max_size: 2,
            connect_timeout: 2.0,
            handshake_fn: None,
        };
        *sync::lock(&client.pool, "test pool").unwrap() = Arc::new(ConnectionPool::new_single(
            (address.ip().to_string(), address.port()),
            config,
        ));

        let client = Arc::new(client);
        let start = Arc::new(Barrier::new(3));
        let workers: Vec<_> = (0..2)
            .map(|_| {
                let client = Arc::clone(&client);
                let start = Arc::clone(&start);
                std::thread::spawn(move || {
                    start.wait();
                    client.send_raw_and_recv(&[1])
                })
            })
            .collect();
        start.wait();

        for worker in workers {
            assert_eq!(worker.join().unwrap().unwrap(), vec![7]);
        }
        assert!(
            server.join().unwrap(),
            "the second pool slot was not usable while the first request awaited a response"
        );
    }

    #[test]
    fn failed_request_discards_the_connection_and_marks_the_client_disconnected() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            drop(stream);
        });

        let client = TdxHqClient::new();
        client.set_auto_retry(false);
        client.set_rate_limit(0);
        *sync::lock(&client.last_server, "test last server").unwrap() =
            Some((address.ip().to_string(), address.port()));
        let config = PoolConfig {
            connect_timeout: 0.1,
            handshake_fn: None,
            ..PoolConfig::default()
        };
        *sync::lock(&client.pool, "test pool").unwrap() = Arc::new(ConnectionPool::new_single(
            (address.ip().to_string(), address.port()),
            config,
        ));
        client.connected.store(true, Ordering::SeqCst);

        assert!(client.send_raw_and_recv(&[1]).is_err());
        server.join().unwrap();
        assert!(!client.is_connected());
        let stats = client.pool_stats();
        assert_eq!(stats.idle, 0);
        assert_eq!(stats.active, 0);
        assert_eq!(stats.total, 0);
    }

    #[test]
    fn shared_client_connect_bursts_can_reconnect_and_disconnect() {
        const CALLERS: usize = 8;
        const ROUNDS: usize = 3;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..ROUNDS {
                let replies = Arc::new(Barrier::new(CALLERS));
                let mut handlers = Vec::new();
                for _ in 0..CALLERS {
                    let (mut stream, _) =
                        accept_before(&listener, Instant::now() + Duration::from_secs(3))
                            .expect("every shared-client caller must connect");
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    stream
                        .set_write_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let replies = Arc::clone(&replies);
                    handlers.push(std::thread::spawn(move || {
                        for (index, command) in
                            [SETUP_CMD1, SETUP_CMD2, SETUP_CMD3].into_iter().enumerate()
                        {
                            let mut request = vec![0; command.len()];
                            stream.read_exact(&mut request).unwrap();
                            assert_eq!(request, command);
                            if index == 2 {
                                replies.wait();
                            }
                            write_test_response(&mut stream);
                        }
                    }));
                }
                for handler in handlers {
                    handler.join().unwrap();
                }
            }
        });
        let client = Arc::new(TdxHqClient::new());
        for _ in 0..ROUNDS {
            let start = Arc::new(Barrier::new(CALLERS + 1));
            let (finished_tx, finished_rx) = std::sync::mpsc::channel();
            let mut workers = Vec::new();
            for _ in 0..CALLERS {
                let client = Arc::clone(&client);
                let start = Arc::clone(&start);
                let finished_tx = finished_tx.clone();
                workers.push(std::thread::spawn(move || {
                    start.wait();
                    let _ =
                        finished_tx.send(client.connect("127.0.0.1", address.port(), Some(1.0)));
                }));
            }
            drop(finished_tx);
            start.wait();
            for _ in 0..CALLERS {
                assert!(finished_rx
                    .recv_timeout(Duration::from_secs(3))
                    .expect("shared reconnect burst did not release its callers")
                    .unwrap());
            }
            for worker in workers {
                worker.join().unwrap();
            }
            assert!(client.is_connected());
        }
        server.join().unwrap();
        let (stopped_tx, stopped_rx) = std::sync::mpsc::channel();
        let stopping = Arc::clone(&client);
        let worker = std::thread::spawn(move || {
            stopping.disconnect();
            let _ = stopped_tx.send(());
        });
        stopped_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("shared client could not stop its heartbeat");
        worker.join().unwrap();
        assert!(!client.is_connected());
    }

    #[test]
    fn reconnect_returns_without_waiting_for_the_previous_heartbeat_tick() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let (handshake_tx, handshake_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) =
                    accept_before(&listener, Instant::now() + Duration::from_secs(3))
                        .expect("configured server must be attempted");
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                stream
                    .set_write_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                for command in [SETUP_CMD1, SETUP_CMD2, SETUP_CMD3] {
                    let mut request = vec![0; command.len()];
                    stream.read_exact(&mut request).unwrap();
                    assert_eq!(request, command);
                    write_test_response(&mut stream);
                }
                handshake_tx.send(()).unwrap();
            }
        });
        let client = Arc::new(TdxHqClient::new());
        assert!(client
            .connect("127.0.0.1", address.port(), Some(1.0))
            .unwrap());
        handshake_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let (finished_tx, finished_rx) = std::sync::mpsc::channel();
        let reconnecting = Arc::clone(&client);
        let worker = std::thread::spawn(move || {
            let _ = finished_tx.send(reconnecting.connect("127.0.0.1", address.port(), Some(1.0)));
        });
        handshake_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("reconnect must finish all handshake replies");
        server.join().unwrap();
        assert!(finished_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("successful reconnect waited for the previous heartbeat tick")
            .unwrap());
        worker.join().unwrap();
        client.disconnect();
        assert!(!client.is_connected());
    }

    #[test]
    fn cached_server_reconnect_returns_after_a_successful_handshake() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let (handshake_tx, handshake_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) =
                    accept_before(&listener, Instant::now() + Duration::from_secs(3))
                        .expect("configured server must be attempted");
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                stream
                    .set_write_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                for command in [SETUP_CMD1, SETUP_CMD2, SETUP_CMD3] {
                    let mut request = vec![0; command.len()];
                    stream.read_exact(&mut request).unwrap();
                    assert_eq!(request, command);
                    write_test_response(&mut stream);
                }
                handshake_tx.send(()).unwrap();
            }
        });

        let client = Arc::new(TdxHqClient::new());
        client.set_servers(&[("loopback", "127.0.0.1", address.port())]);
        assert!(client.connect_to_any(Some(1.0)).unwrap());
        handshake_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("initial connection must finish its handshake");
        client.disconnect();
        assert!(!client.is_connected());
        // Both connections use connect_to_any, which does not start a heartbeat.
        // The public connect/disconnect sequence creates the cached state, so a
        // post-handshake stall is not caused by fixture-only state injection.
        let (finished_tx, finished_rx) = std::sync::mpsc::channel();
        let reconnecting = Arc::clone(&client);
        let worker = std::thread::spawn(move || {
            let _ = finished_tx.send(reconnecting.connect_to_any(Some(1.0)));
        });
        handshake_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("all three cached-server handshake replies must complete");
        server.join().unwrap();
        assert!(finished_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("cached reconnect held its state lock after the handshake")
            .unwrap());
        worker.join().unwrap();
        assert!(client.is_connected());
        assert_eq!(
            client.connected_server(),
            Some((address.ip().to_string(), address.port()))
        );
        client.disconnect();
    }

    #[test]
    fn reconnect_candidates_preserve_custom_primary_and_all_known_fallbacks() {
        let client = TdxHqClient::new();
        client.set_servers(&[
            ("custom", "127.0.0.1", 17709),
            (
                "primary duplicate",
                PRIMARY_SERVERS[0].1,
                PRIMARY_SERVERS[0].2,
            ),
        ]);

        let candidates = client.reconnect_candidates();

        assert_eq!(candidates[0], ("127.0.0.1".to_owned(), 17709));
        assert_eq!(
            candidates
                .iter()
                .filter(|candidate| {
                    candidate.0 == PRIMARY_SERVERS[0].1 && candidate.1 == PRIMARY_SERVERS[0].2
                })
                .count(),
            1
        );
        assert!(candidates.iter().any(|candidate| {
            candidate.0 == ALL_KNOWN_SERVERS[ALL_KNOWN_SERVERS.len() - 1].1
                && candidate.1 == ALL_KNOWN_SERVERS[ALL_KNOWN_SERVERS.len() - 1].2
        }));
    }

    fn local_failure_client() -> TdxHqClient {
        let client = TdxHqClient::new();
        client.set_auto_retry(false);
        client.set_rate_limit(0);
        client.set_rate_limit_daily(0);
        client.rate_limiter_minute.set_rps(0);
        *sync::lock(&client.last_server, "test last server").unwrap() =
            Some(("127.0.0.1".into(), 1));
        let config = PoolConfig {
            connect_timeout: 0.01,
            handshake_fn: None,
            ..PoolConfig::default()
        };
        *sync::lock(&client.pool, "test pool").unwrap() =
            Arc::new(ConnectionPool::new_single(("127.0.0.1".into(), 1), config));
        client
    }

    fn source_bar(date: (u32, u32, u32)) -> SecurityBar {
        SecurityBar {
            open: 10.0,
            close: 10.5,
            high: 11.0,
            low: 9.5,
            vol: 100.0,
            amount: 1_000.0,
            year: date.0,
            month: date.1,
            day: date.2,
            hour: 0,
            minute: 0,
            datetime: format!("{:04}-{:02}-{:02}", date.0, date.1, date.2),
        }
    }

    fn source_xdxr(date: (u32, u32, u32), category: u32) -> XdXrInfo {
        XdXrInfo {
            year: date.0,
            month: date.1,
            day: date.2,
            category,
            name: "fixture".into(),
            fenhong: None,
            peigujia: None,
            songzhuangu: None,
            peigu: None,
            suogu: None,
            panqianliutong: None,
            panhouliutong: None,
            qianzongguben: None,
            houzongguben: None,
            fenshu: None,
            xingquanjia: None,
        }
    }

    #[test]
    fn client_configuration_and_server_selection_are_explicit_offline() {
        let client = local_failure_client();
        assert!(!client.is_connected());
        assert_eq!(client.connected_server(), Some(("127.0.0.1".into(), 1)));

        client.set_servers(&[("first", "127.0.0.1", 1)]);
        client.add_server("preferred", "127.0.0.2", 2);
        client.reorder_servers(&[("preferred", "127.0.0.2", 2), ("first", "127.0.0.1", 1)]);
        client.block_server("127.0.0.1", 1);
        client.block_server("127.0.0.1", 1);
        client.block_server("127.0.0.2", 2);
        assert_eq!(client.blocked_servers().len(), 2);
        client.unblock_server("127.0.0.2", 2);
        assert_eq!(client.blocked_servers().len(), 1);
        client.clear_blocked_servers();
        assert!(client.blocked_servers().is_empty());

        client.block_server_for("127.0.0.3", 3, Duration::from_millis(500));
        assert_eq!(client.blocked_servers().len(), 1);
        assert!(client.is_server_blocked("127.0.0.3", 3));
        std::thread::sleep(Duration::from_millis(700));
        assert!(client.blocked_servers().is_empty());
        assert!(!client.is_server_blocked("127.0.0.3", 3));

        client.set_cache_ttl(1);
        client.set_connect_timeout(0.01);
        client.set_rate_limit(25);
        client.set_rate_limit_daily(10);
        assert_eq!(client.rate_limit_minute(), 10);
        assert_eq!(client.pool_stats().total, 0);
        assert!(client.connect("127.0.0.1", 1, Some(0.01)).is_err());

        client.connected.store(true, Ordering::SeqCst);
        assert!(client.connect_to_any(Some(0.01)).unwrap());
        client.connected.store(false, Ordering::SeqCst);

        let blocked_until = Instant::now() + Duration::from_secs(60);
        let mut blocked = Vec::new();
        blocked.extend(
            PRIMARY_SERVERS
                .iter()
                .map(|(_, ip, port)| ((*ip).to_owned(), *port, blocked_until)),
        );
        blocked.extend(
            ALL_KNOWN_SERVERS
                .iter()
                .map(|(_, ip, port)| ((*ip).to_owned(), *port, blocked_until)),
        );
        blocked.push(("127.0.0.1".into(), 1, blocked_until));
        blocked.push(("127.0.0.2".into(), 2, blocked_until));
        *sync::lock(&client.blocked_servers, "test blocked servers").unwrap() = blocked;
        assert!(client.connect_to_any(Some(0.01)).is_err());
        client.disconnect();
        assert!(!client.is_connected());
    }

    #[test]
    fn every_blocking_request_builder_propagates_local_connection_failure() {
        let client = local_failure_client();

        assert!(client.send_raw_and_recv(&[1, 2, 3]).is_err());
        assert!(client
            .get_security_bars(KLINE_DAILY, 1, "600001", 0, 5, 0)
            .is_err());
        assert!(client
            .get_security_bars(KLINE_DAILY, 1, "880001", 0, 5, 0)
            .is_err());
        assert!(client
            .get_security_bars_all(KLINE_DAILY, 1, "600001", 801, 0)
            .is_err());
        assert!(client
            .get_index_bars(KLINE_DAILY, 1, "000001", 0, 5, 1)
            .is_err());
        assert!(client
            .get_index_bars_all(KLINE_DAILY, 1, "000001", 801, 1)
            .is_err());
        assert!(client.get_security_quotes(&[(1, "600001")]).is_err());
        assert!(client.get_security_list(1, 0).is_err());
        assert!(client.get_security_list(1, 1).is_err());
        assert!(client.get_security_count(1).is_err());
        assert!(client.get_minute_time_data(1, "600001").is_err());
        assert!(client
            .get_history_minute_time_data(1, "600001", 20_260_725)
            .is_err());
        assert!(client.get_transaction_data(1, "600001", 0, 5).is_err());
        assert!(client
            .get_history_transaction_data(1, "600001", 0, 5, 20_260_725)
            .is_err());
        assert!(client.get_finance_info(1, "600001").is_err());
        assert!(client.get_xdxr_info(1, "600001").is_err());
        assert!(client.get_block_info_meta("block.dat").is_err());
        assert!(client.get_block_info("block.dat", 0, 10).is_err());
        assert!(client.get_and_parse_block_info("block.dat").is_err());
    }

    #[test]
    fn factor_context_boundaries_do_not_fabricate_history() {
        let client = local_failure_client();
        let recent = source_bar((2026, 7, 25));
        let event = source_xdxr((2025, 7, 25), 1);
        assert!(client
            .fetch_context_for_factors(KLINE_DAILY, 1, "600001", &[], std::slice::from_ref(&event),)
            .unwrap()
            .is_empty());
        assert!(client
            .fetch_context_for_factors(KLINE_DAILY, 1, "600001", std::slice::from_ref(&recent), &[])
            .unwrap()
            .is_empty());
        assert!(client
            .fetch_context_for_factors(
                KLINE_DAILY,
                1,
                "600001",
                std::slice::from_ref(&recent),
                &[source_xdxr((2025, 7, 25), 2)]
            )
            .unwrap()
            .is_empty());
        assert!(client
            .fetch_context_for_factors(
                KLINE_DAILY,
                1,
                "600001",
                &[source_bar((2024, 7, 25))],
                std::slice::from_ref(&event)
            )
            .unwrap()
            .is_empty());
        assert!(client
            .fetch_context_for_factors(KLINE_DAILY, 1, "600001", &[recent], &[event])
            .unwrap()
            .is_empty());

        for tier in [
            utils::FqContextTier::Low,
            utils::FqContextTier::Mid,
            utils::FqContextTier::High,
        ] {
            client.set_fq_context_tier(tier);
            assert_eq!(client.fq_context_tier(), tier);
        }
    }
}
