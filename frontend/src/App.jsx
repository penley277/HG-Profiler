import React, { useEffect, useState } from "react";
import { fetchHealth, probeTarget, startSession, stopSession } from "./api.js";
import Dashboard from "./components/Dashboard.jsx";
import ProfilePanel from "./components/ProfilePanel.jsx";
import TargetForm from "./components/TargetForm.jsx";
import { useSessionStream } from "./hooks/useSessionStream.js";

const VENDORS = [
  { id: "nvidia", name: "NVIDIA", tool: "nvidia-smi", signals: "11" },
  { id: "ascend", name: "华为昇腾", tool: "npu-smi", signals: "8" },
  { id: "hygon", name: "海光 DCU", tool: "rocm-smi", signals: "10" },
];

function Clock() {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const timer = setInterval(() => setNow(new Date()), 1000);
    return () => clearInterval(timer);
  }, []);
  return (
    <span className="clock">
      {now.toLocaleTimeString("en-GB", { hour12: false })}
    </span>
  );
}

function EmptyState() {
  return (
    <section className="standby">
      <div className="standby-head">
        <span className="kicker">STANDBY / NO SIGNAL</span>
        <div className="standby-title">
          <h1>选择目标，开始读数。</h1>
          <p>
            在左侧选择本地、SSH 或容器目标，探测芯片后开始采样。
            所有读数由目标环境中的厂商工具直接产生。
          </p>
        </div>
      </div>

      <div className="standby-board">
        <div className="scope">
          <div className="scope-head">
            <span>CHANNEL&nbsp;A</span>
            <span>UTIL / MEM / TEMP / PWR</span>
          </div>
          <svg className="scope-face" viewBox="0 0 720 236" role="img" aria-label="等待采样信号">
            {[60, 140, 220, 300, 380, 460, 540, 620, 700].map((x) => (
              <line key={`x${x}`} className="scope-grid" x1={x} x2={x} y1="12" y2="204" />
            ))}
            {[12, 60, 108, 156, 204].map((y) => (
              <line key={`y${y}`} className="scope-grid" x1="24" x2="696" y1={y} y2={y} />
            ))}
            <line className="scope-axis" x1="24" x2="696" y1="204" y2="204" />
            <path className="scope-trace" d="M24 154 H696" />
            <rect className="scope-caret" x="688" y="148" width="8" height="12" />
            <text className="scope-label" x="30" y="196">AWAITING SIGNAL</text>
            <text className="scope-tick" x="24" y="228">0</text>
            <text className="scope-tick" x="672" y="228">100</text>
          </svg>
          <div className="scope-foot">
            <span>UTIL</span>
            <span>MEM</span>
            <span>TEMP</span>
            <span>PWR</span>
            <span className="scope-status">STANDBY</span>
          </div>
        </div>

        <div className="vendor-matrix">
          <div className="matrix-head">
            <span>VENDOR</span>
            <span>TOOL</span>
            <span>METRICS</span>
            <span>MODE</span>
          </div>
          {VENDORS.map((vendor) => (
            <div className="matrix-row" key={vendor.id}>
              <span className={`matrix-vendor vendor-${vendor.id}`}>
                <i />
                {vendor.name}
              </span>
              <code>{vendor.tool}</code>
              <span className="matrix-num">{vendor.signals}</span>
              <span className="matrix-mode">AUTO</span>
            </div>
          ))}
          <p className="matrix-note">
            探测阶段自动识别厂商；深度剖析额外接入 ncu / nsys。
          </p>
        </div>
      </div>

      <ol className="sequence">
        <li><span>01</span>选择目标<em>TARGET</em></li>
        <li><span>02</span>探测芯片<em>PROBE</em></li>
        <li><span>03</span>启动采样<em>SAMPLE</em></li>
        <li><span>04</span>导出数据<em>EXPORT</em></li>
      </ol>
    </section>
  );
}

function ProfileGate() {
  return (
    <section className="standby gate">
      <span className="kicker">DEEP PROFILE / WAITING</span>
      <h1>先探测，再让 ncu / nsys 接管。</h1>
      <p>
        深度剖析复用左侧已探测的目标。选择目标并点击「探测设备」后，
        可启动逐 kernel 计数器采集或 CUDA 时间线剖析。
      </p>
      <div className="gate-list">
        <div><span>01</span><strong>选择目标</strong><em>本地 / SSH / 容器</em></div>
        <div><span>02</span><strong>探测设备</strong><em>确认 ncu / nsys 可用</em></div>
        <div><span>03</span><strong>输入命令</strong><em>workload 在目标环境执行</em></div>
      </div>
    </section>
  );
}

export default function App() {
  const [view, setView] = useState("monitor");
  const [probe, setProbe] = useState(null);
  const [probedTarget, setProbedTarget] = useState(null);
  const [session, setSession] = useState(null);
  const [busy, setBusy] = useState(null);
  const [error, setError] = useState(null);
  const [health, setHealth] = useState(null);

  const stream = useSessionStream(session ? session.id : null);
  const status = stream.status || (session ? session.status : null);
  const live = Boolean(session) && status !== "stopped";

  useEffect(() => {
    let active = true;
    fetchHealth()
      .then((payload) => active && setHealth(payload))
      .catch(() => active && setHealth(null));
    return () => {
      active = false;
    };
  }, []);

  const handleProbe = async (target) => {
    setBusy("probe");
    setError(null);
    try {
      const result = await probeTarget(target);
      setProbe(result);
      setProbedTarget(target);
    } catch (err) {
      setProbe(null);
      setProbedTarget(null);
      setError(err.message);
    } finally {
      setBusy(null);
    }
  };

  const handleStart = async (target, options) => {
    setBusy("start");
    setError(null);
    try {
      const created = await startSession({
        target,
        interval_s: options.interval_s,
        label: options.label,
      });
      setSession(created.session);
    } catch (err) {
      setError(err.message);
    } finally {
      setBusy(null);
    }
  };

  const handleStop = async () => {
    if (!session) return;
    setBusy("stop");
    try {
      const info = await stopSession(session.id);
      setSession(info);
    } catch (err) {
      setError(err.message);
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="app">
      <header className="topbar">
        <div className="brand">
          <span className="brand-mark" aria-hidden="true" />
          <span className="brand-word">HG<span>/</span>PROFILER</span>
          <span className="brand-sub">GPU · NPU TELEMETRY</span>
        </div>

        <nav className="view-tabs" role="tablist" aria-label="视图">
          <button
            type="button"
            role="tab"
            aria-selected={view === "monitor"}
            className={view === "monitor" ? "active" : ""}
            onClick={() => setView("monitor")}
          >
            <span>01</span>硬件监控
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={view === "profile"}
            className={view === "profile" ? "active" : ""}
            onClick={() => setView("profile")}
          >
            <span>02</span>深度剖析
          </button>
        </nav>

        <div className="sysline">
          <span className={`sys-dot ${health ? "online" : "offline"}`} />
          <span className="sys-text">{health ? "API ONLINE" : "API OFFLINE"}</span>
          {session && (
            <>
              <span className="sys-sep">/</span>
              <span className={`sys-text ${live ? "sampling" : ""}`}>
                {live ? "SAMPLING" : "IDLE"}
              </span>
            </>
          )}
          <span className="sys-sep">/</span>
          <Clock />
        </div>
      </header>

      <div
        className={`frame${live ? " is-live" : ""}${
          view === "profile" && probe ? " is-profile" : ""
        }`}
      >
        <aside className="rail">
          <TargetForm
            onProbe={handleProbe}
            onStart={handleStart}
            onTargetChange={() => {
              setProbe(null);
              setProbedTarget(null);
            }}
            probe={probe}
            busy={busy}
            disabled={live}
          />
          <footer className="rail-foot">
            <div><span>TRANSPORT</span><em>LOCAL / SSH / CONTAINER</em></div>
            <div><span>CONTROL PLANE</span><em>FASTAPI · WS</em></div>
          </footer>
        </aside>

        <main className="canvas">
          {error && (
            <div className="console-strip error" role="alert">
              <span className="strip-tag">ERR</span>
              <p>{error}</p>
              <button type="button" className="strip-close" onClick={() => setError(null)} aria-label="关闭">
                ×
              </button>
            </div>
          )}

          {view === "profile" ? (
            probe && probedTarget ? (
              <ProfilePanel target={probedTarget} probe={probe} />
            ) : (
              <ProfileGate />
            )
          ) : session ? (
            <Dashboard
              session={session}
              stream={stream}
              onStop={handleStop}
              stopping={busy === "stop"}
            />
          ) : (
            <EmptyState />
          )}
        </main>
      </div>
    </div>
  );
}
