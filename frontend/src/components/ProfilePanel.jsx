import React, { useEffect, useState } from "react";
import {
  cancelProfilingJob,
  fetchProfilerCatalog,
  fetchProfilingJob,
  fetchProfilingJobs,
  probeProfilerTools,
  startProfilingJob,
} from "../api.js";
import { useProfilingJob } from "../hooks/useProfilingJob.js";

const JOB_STATUS = {
  running: "采集中",
  succeeded: "已完成",
  failed: "失败",
  cancelled: "已取消",
};

function statusPillClass(status) {
  if (status === "succeeded") return "status-succeeded";
  if (status === "failed") return "status-error";
  if (status === "cancelled") return "status-stopped";
  return `status-${status}`;
}

function elapsedSeconds(job) {
  if (!job || !job.started_at) return 0;
  const end = job.finished_at || Date.now() / 1000;
  return Math.max(0, Math.round(end - job.started_at));
}

export function ResultView({ result }) {
  if (!result) return null;
  return (
    <div className="profiling-result">
      {result.summary.length > 0 && (
        <div className="summary-bar">
          {result.summary.map((item) => (
            <div key={item.label}>
              <span>{item.label}</span>
              <strong>{item.value}</strong>
            </div>
          ))}
        </div>
      )}
      {result.tables.map((table, index) => (
        <div className="result-table" key={`${table.title}-${index}`}>
          <div className="result-table-head">
            <h3>{table.title}</h3>
            <span>{table.rows.length} ROWS</span>
          </div>
          <div className="table-wrap">
            <table className="data-table result-data">
              <thead>
                <tr>
                  {table.columns.map((column) => (
                    <th key={column}>{column}</th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {table.rows.map((row, rowIndex) => (
                  <tr key={rowIndex}>
                    {row.map((cell, cellIndex) => (
                      <td key={cellIndex} title={cell}>
                        {cell}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      ))}
    </div>
  );
}

function JobPanel({ job, stopping, onCancel }) {
  if (!job) return null;
  const running = job.status === "running";
  const reportPath = job.report_path || (job.result && job.result.report_path);
  return (
    <section className="profiling-job">
      <div className="job-head">
        <div className="job-title">
          <span className="kicker">JOB / {job.id} · {job.tool.toUpperCase()}</span>
          <h2>{job.tool_label}</h2>
          <code className="command-line">{job.command}</code>
        </div>
        <div className="job-actions">
          <span className={`live-state ${statusPillClass(job.status)}`}>
            <i />
            {JOB_STATUS[job.status] || job.status}
          </span>
          {running ? (
            <button type="button" className="btn danger" onClick={onCancel} disabled={stopping}>
              {stopping ? "取消中…" : "取消任务"}
            </button>
          ) : (
            <>
              <a className="text-action" href={`/api/profilers/jobs/${job.id}/export`}>
                JSON ↓
              </a>
              <a className="text-action" href={`/api/profilers/jobs/${job.id}/log`}>
                LOG ↓
              </a>
            </>
          )}
        </div>
      </div>

      <div className="job-stats">
        <div><span>STAGE</span><strong>{job.stage || "—"}</strong></div>
        <div><span>ELAPSED</span><strong>{elapsedSeconds(job)}s</strong></div>
        <div><span>PRESET</span><strong>{job.preset}</strong></div>
        <div><span>EXIT</span><strong>{job.return_code === null || job.return_code === undefined ? "—" : job.return_code}</strong></div>
      </div>

      {reportPath && (
        <p className="report-path"><span>REPORT</span><code>{reportPath}</code></p>
      )}

      {job.error && job.status !== "cancelled" && (
        <div className={`console-strip ${job.status === "failed" ? "error" : "warning"}`} role="status">
          <span className="strip-tag">{job.status === "failed" ? "ERR" : "WARN"}</span>
          <p>{job.error}</p>
        </div>
      )}

      {job.result && <ResultView result={job.result} />}

      {job.log && (
        <details className="log-box">
          <summary>RAW OUTPUT <span>{job.log.split("\n").length} LINES</span></summary>
          <pre>{job.log}</pre>
        </details>
      )}
    </section>
  );
}

export default function ProfilePanel({ target, probe }) {
  const [catalog, setCatalog] = useState([]);
  const [tools, setTools] = useState(probe.tools || []);
  const [toolId, setToolId] = useState(null);
  const [command, setCommand] = useState("");
  const [preset, setPreset] = useState("");
  const [metricsText, setMetricsText] = useState("");
  const [kernel, setKernel] = useState("");
  const [launchCount, setLaunchCount] = useState("1");
  const [timeout, setTimeout_] = useState("600");
  const [job, setJob] = useState(null);
  const [recent, setRecent] = useState([]);
  const [busy, setBusy] = useState(false);
  const [checking, setChecking] = useState(false);
  const [error, setError] = useState(null);
  const stream = useProfilingJob(job ? job.id : null);
  const current = stream.job || job;
  const active = Boolean(current) && current.status === "running";

  useEffect(() => {
    setTools(probe.tools || []);
  }, [probe]);

  useEffect(() => {
    let alive = true;
    fetchProfilerCatalog()
      .then((value) => alive && setCatalog(value))
      .catch((err) => alive && setError(err.message));
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    if (!tools.some((tool) => tool.id === toolId && tool.available)) {
      const first = tools.find((tool) => tool.available);
      setToolId(first ? first.id : null);
    }
  }, [tools, toolId]);

  const spec = catalog.find((tool) => tool.id === toolId);

  useEffect(() => {
    if (spec) setPreset(spec.presets[0] ? spec.presets[0].id : "");
  }, [toolId, catalog]);

  const [, setTick] = useState(0);
  useEffect(() => {
    if (!active) return undefined;
    const timer = setInterval(() => setTick((value) => value + 1), 1000);
    return () => clearInterval(timer);
  }, [active]);

  useEffect(() => {
    let alive = true;
    fetchProfilingJobs()
      .then((value) => alive && setRecent(value))
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [job ? job.id : null, current ? current.status : null]);

  useEffect(() => {
    if (!job) return;
    window.requestAnimationFrame(() => {
      document
        .querySelector(".profiling-job")
        ?.scrollIntoView({ behavior: "smooth", block: "start" });
    });
  }, [job ? job.id : null]);

  const openRecent = async (jobId) => {
    setBusy(true);
    setError(null);
    try {
      setJob(await fetchProfilingJob(jobId));
    } catch (err) {
      setError(err.message);
    } finally {
      setBusy(false);
    }
  };

  const recheckTools = async () => {
    setChecking(true);
    setError(null);
    try {
      setTools(await probeProfilerTools(target));
    } catch (err) {
      setError(err.message);
    } finally {
      setChecking(false);
    }
  };

  const start = async (event) => {
    event.preventDefault();
    if (!toolId) return;
    setBusy(true);
    setError(null);
    const customMetrics = metricsText
      .split(/[,\s]+/)
      .map((item) => item.trim())
      .filter(Boolean);
    try {
      const created = await startProfilingJob({
        target,
        tool: toolId,
        command: command.trim(),
        preset: customMetrics.length > 0 ? null : preset || null,
        metrics: customMetrics,
        kernel_name: toolId === "ncu" && kernel.trim() ? kernel.trim() : null,
        launch_count: Number(launchCount) || 1,
        timeout_s: Number(timeout) || 600,
      });
      setJob(created);
    } catch (err) {
      setError(err.message);
    } finally {
      setBusy(false);
    }
  };

  const cancel = async () => {
    if (!current) return;
    setBusy(true);
    try {
      const updated = await cancelProfilingJob(current.id);
      setJob(updated);
    } catch (err) {
      setError(err.message);
    } finally {
      setBusy(false);
    }
  };

  const available = tools.filter((tool) => tool.available);

  return (
    <section className="dashboard profile-dashboard">
      <header className="profile-head">
        <span className="kicker">DEEP PROFILE / {available.length} TOOLS READY</span>
        <div className="profile-head-row">
          <h1>深度剖析</h1>
          <div className="profile-tools">
            {tools.map((tool) => (
              <span
                key={tool.id}
                className={`tool-state ${tool.available ? "on" : "off"}`}
                title={tool.error || tool.label}
              >
                <i />
                {tool.id}
                <em>{tool.available ? tool.version || "ready" : "missing"}</em>
              </span>
            ))}
            {tools.length === 0 && <span className="tool-state off">no profilers</span>}
            <button
              type="button"
              className="btn ghost small"
              onClick={recheckTools}
              disabled={checking || active}
            >
              {checking ? "检测中…" : "重新检测"}
            </button>
          </div>
        </div>
        <p>
          {probe.vendor_label} · {probe.target_label}。命令在目标环境执行，
          结果解析后返回浏览器。
        </p>
      </header>

      {error && (
        <div className="console-strip error" role="alert">
          <span className="strip-tag">ERR</span>
          <p>{error}</p>
          <button type="button" className="strip-close" onClick={() => setError(null)}>
            ×
          </button>
        </div>
      )}

      {available.length === 0 ? (
        <div className="tool-empty">
          <span className="kicker">UNAVAILABLE</span>
          <h2>未找到 ncu / nsys</h2>
          <p>
            深度剖析依赖目标环境中的 Nsight Compute 与 Nsight Systems。安装 CUDA
            Toolkit / Nsight 组件后，在目标环境确认：
          </p>
          <pre>ncu --version{"\n"}nsys --version</pre>
          <p className="micro-hint">安装完成后点击「重新检测」。</p>
        </div>
      ) : (
        <form className="profile-form" onSubmit={start}>
          <div className="section-rule">
            <span>01</span>
            <h2>选择工具</h2>
            <em>TOOL</em>
          </div>
          <div className="tool-select">
            {available.map((tool, index) => (
              <button
                key={tool.id}
                type="button"
                className={`tool-option ${toolId === tool.id ? "active" : ""}`}
                onClick={() => setToolId(tool.id)}
                disabled={active}
              >
                <span className="tool-index">{String.fromCharCode(65 + index)}</span>
                <span className="tool-copy">
                  <strong>{tool.label}</strong>
                  <em>{tool.id === "ncu" ? "逐 kernel 硬件计数器" : "CUDA / NVTX 时间线"}</em>
                </span>
                <span className="tool-version">{tool.version || "ready"}</span>
              </button>
            ))}
          </div>

          <div className="section-rule">
            <span>02</span>
            <h2>剖析命令</h2>
            <em>COMMAND</em>
          </div>
          <fieldset disabled={active}>
            <div className="command-editor">
              <span className="prompt" aria-hidden="true">$</span>
              <textarea
                rows="3"
                value={command}
                onChange={(event) => setCommand(event.target.value)}
                placeholder="python train.py --steps 20   或   ./benchmark --iters 10"
                spellCheck="false"
                aria-label="剖析命令"
              />
            </div>

            <div className="section-rule sub">
              <span>03</span>
              <h2>采集参数</h2>
              <em>OPTIONS</em>
            </div>

            {toolId === "ncu" && spec && (
              <div className="form-grid profile-options">
                <label className="field">
                  <span>指标预设<em>PRESET</em></span>
                  <select value={preset} onChange={(event) => setPreset(event.target.value)}>
                    {spec.presets.map((item) => (
                      <option key={item.id} value={item.id}>
                        {item.label}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="field">
                  <span>Kernel 过滤<em>REGEX</em></span>
                  <input
                    type="text"
                    value={kernel}
                    onChange={(event) => setKernel(event.target.value)}
                    placeholder=".*gemm.*"
                    spellCheck="false"
                  />
                </label>
                <label className="field">
                  <span>每个 kernel 次数<em>LAUNCHES</em></span>
                  <input
                    type="number"
                    min="1"
                    max="100"
                    value={launchCount}
                    onChange={(event) => setLaunchCount(event.target.value)}
                  />
                </label>
                <label className="field">
                  <span>自定义指标<em>METRICS</em></span>
                  <input
                    type="text"
                    value={metricsText}
                    onChange={(event) => setMetricsText(event.target.value)}
                    placeholder="逗号分隔，覆盖预设"
                    spellCheck="false"
                  />
                </label>
              </div>
            )}

            {toolId === "nsys" && (
              <p className="mode-hint">
                采集 <code>cuda,nvtx,osrt</code>，生成 GPU Kernel 与 CUDA API
                汇总。报告保留在目标环境 <code>/tmp/hg-profiler-*</code>。
              </p>
            )}

            <div className="form-grid profile-options">
              <label className="field">
                <span>超时时间<em>TIMEOUT</em></span>
                <div className="input-suffix">
                  <input
                    type="number"
                    min="10"
                    max="3600"
                    value={timeout}
                    onChange={(event) => setTimeout_(event.target.value)}
                  />
                  <span>s</span>
                </div>
              </label>
              <p className="security-note">
                <span>!</span>
                命令以目标用户权限执行，请仅运行可信 workload。
              </p>
            </div>

            <div className="submit-row">
              <span className="mono-note">
                {toolId === "ncu" ? "NCU / COUNTER" : "NSYS / TRACE"}
              </span>
              <button type="submit" className="btn primary" disabled={busy || active || !command.trim()}>
                {busy && !active ? "提交中…" : "启动剖析"}<span aria-hidden="true">↗</span>
              </button>
            </div>
          </fieldset>
        </form>
      )}

      <JobPanel job={current} stopping={busy} onCancel={cancel} />

      <section className="history-block">
        <div className="section-rule">
          <span>04</span>
          <h2>最近任务</h2>
          <em>HISTORY</em>
          <span className="rule-note">
            {recent.length > 0 ? `最近 ${Math.min(recent.length, 6)} 条` : "NO RUNS"}
          </span>
        </div>
        {recent.length === 0 ? (
          <p className="history-empty">
            暂无剖析记录。任务完成后，结果与日志会保留在这里。
          </p>
        ) : (
          <ul className="job-history">
            {recent.slice(0, 6).map((item) => (
              <li key={item.id}>
                <span className={`history-dot ${statusPillClass(item.status)}`} />
                <span className="history-tool">{item.tool.toUpperCase()}</span>
                <div className="history-main">
                  <strong>{item.tool_label}</strong>
                  <code>{item.command}</code>
                </div>
                <span className="history-meta">
                  {JOB_STATUS[item.status] || item.status}
                  <em>
                    {new Date(item.created_at * 1000).toLocaleTimeString("en-GB", {
                      hour12: false,
                    })}
                  </em>
                </span>
                <button
                  type="button"
                  className="text-action"
                  onClick={() => openRecent(item.id)}
                  disabled={busy}
                >
                  打开 →
                </button>
              </li>
            ))}
          </ul>
        )}
      </section>
    </section>
  );
}
