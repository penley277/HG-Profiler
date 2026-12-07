import React, { useState } from "react";
import { formatMetric } from "../utils.js";

const MODES = [
  { id: "local", label: "本地", code: "LOCAL" },
  { id: "ssh", label: "SSH 远程", code: "SSH" },
  { id: "container", label: "容器", code: "CONTAINER" },
];

export default function TargetForm({ onProbe, onStart, onTargetChange, probe, busy, disabled }) {
  const [mode, setMode] = useState("local");
  const [host, setHost] = useState("");
  const [port, setPort] = useState("22");
  const [user, setUser] = useState("");
  const [password, setPassword] = useState("");
  const [keyPath, setKeyPath] = useState("");
  const [runtime, setRuntime] = useState("docker");
  const [container, setContainer] = useState("");
  const [remoteContainer, setRemoteContainer] = useState(false);
  const [interval, setInterval] = useState("1");
  const [label, setLabel] = useState("");

  const change = (setter) => (event) => {
    setter(event.target.value);
    onTargetChange();
  };

  const switchMode = (next) => {
    setMode(next);
    onTargetChange();
  };

  const sshPayload = () => ({
    kind: "ssh",
    host: host.trim(),
    port: Number(port) || 22,
    user: user.trim(),
    ...(password ? { password } : {}),
    ...(keyPath.trim() ? { key_path: keyPath.trim() } : {}),
  });

  const buildTarget = () => {
    if (mode === "local") return { kind: "local" };
    if (mode === "ssh") return sshPayload();
    return {
      kind: "container",
      runtime,
      container: container.trim(),
      host: remoteContainer && host.trim() ? sshPayload() : null,
    };
  };

  const probing = busy === "probe";
  const starting = busy === "start";
  const needsHost = mode === "ssh" || (mode === "container" && remoteContainer);
  const canProbe =
    !disabled &&
    !busy &&
    (mode === "local" ||
      ((mode === "container" ? container.trim() : true) &&
        (!needsHost || (host.trim() && user.trim()))));
  const canStart = probe && !disabled && !busy;

  const submit = (event) => {
    event.preventDefault();
    if (!canStart) return;
    onStart(buildTarget(), {
      interval_s: Number(interval) || 1,
      label: label.trim(),
    });
  };

  return (
    <section className="rail-block">
      <div className="block-head">
        <span className="block-index">01</span>
        <h2>采集目标</h2>
        <span className="block-meta">TARGET</span>
      </div>

      <div className="mode-switch" role="tablist" aria-label="采集目标类型">
        {MODES.map((item) => (
          <button
            key={item.id}
            type="button"
            role="tab"
            aria-selected={mode === item.id}
            className={mode === item.id ? "active" : ""}
            onClick={() => switchMode(item.id)}
            disabled={disabled}
          >
            {item.label}
            <em>{item.code}</em>
          </button>
        ))}
      </div>

      {disabled && <p className="lock-note">采样进行中 · 目标参数已锁定</p>}

      <form className="target-form" onSubmit={submit}>
        <fieldset disabled={disabled}>
          {mode === "local" && (
            <p className="mode-hint">
              命令在本控制台主机执行，自动尝试 <code>nvidia-smi</code> /{" "}
              <code>npu-smi</code> / <code>rocm-smi</code>。
            </p>
          )}

          {(mode === "ssh" || (mode === "container" && remoteContainer)) && (
            <div className="form-grid">
              <label className="field span-2">
                <span>主机地址<em>HOST</em></span>
                <input
                  type="text"
                  value={host}
                  onChange={change(setHost)}
                  placeholder="10.0.0.8"
                  autoComplete="off"
                />
              </label>
              <label className="field">
                <span>SSH 端口<em>PORT</em></span>
                <input type="number" min="1" max="65535" value={port} onChange={change(setPort)} />
              </label>
              <label className="field">
                <span>用户名<em>USER</em></span>
                <input
                  type="text"
                  value={user}
                  onChange={change(setUser)}
                  placeholder="root"
                  autoComplete="username"
                />
              </label>
              <label className="field">
                <span>密码<em>PASSWORD</em></span>
                <input
                  type="password"
                  value={password}
                  onChange={change(setPassword)}
                  placeholder="留空则用密钥"
                  autoComplete="current-password"
                />
              </label>
              <label className="field">
                <span>私钥路径<em>IDENTITY</em></span>
                <input
                  type="text"
                  value={keyPath}
                  onChange={change(setKeyPath)}
                  placeholder="~/.ssh/id_ed25519"
                  autoComplete="off"
                />
              </label>
            </div>
          )}

          {mode === "container" && (
            <>
              <div className="form-grid">
                <label className="field">
                  <span>运行时<em>RUNTIME</em></span>
                  <select value={runtime} onChange={change(setRuntime)}>
                    <option value="docker">docker</option>
                    <option value="podman">podman</option>
                  </select>
                </label>
                <label className="field">
                  <span>容器名称<em>CONTAINER</em></span>
                  <input
                    type="text"
                    value={container}
                    onChange={change(setContainer)}
                    placeholder="trainer-0"
                    autoComplete="off"
                  />
                </label>
              </div>
              <label className="check-line">
                <input
                  type="checkbox"
                  checked={remoteContainer}
                  onChange={(event) => {
                    setRemoteContainer(event.target.checked);
                    onTargetChange();
                  }}
                />
                容器位于远程主机
              </label>
            </>
          )}

          <div className="form-grid pair">
            <label className="field">
              <span>采样间隔<em>INTERVAL</em></span>
              <div className="input-suffix">
                <input
                  type="number"
                  min="0.2"
                  max="60"
                  step="0.1"
                  value={interval}
                  onChange={(event) => setInterval(event.target.value)}
                />
                <span>s</span>
              </div>
            </label>
            <label className="field">
              <span>会话标签<em>LABEL</em></span>
              <input
                type="text"
                value={label}
                onChange={(event) => setLabel(event.target.value)}
                placeholder="可选"
                maxLength="80"
              />
            </label>
          </div>

          <div className="rail-actions">
            <button
              type="button"
              className={`btn ${probe ? "ghost" : "primary"}`}
              onClick={() => onProbe(buildTarget())}
              disabled={!canProbe || probing}
            >
              {probing ? "探测中…" : "探测设备"}
            </button>
            <button type="submit" className={`btn ${probe ? "primary" : "ghost"}`} disabled={!canStart}>
              {starting ? "启动中…" : "开始采集"}<span aria-hidden="true">→</span>
            </button>
          </div>
          {!probe && !disabled && <p className="micro-hint">先探测，确认设备与可用指标。</p>}
        </fieldset>
      </form>

      {probe && (
        <div className="detected">
          <div className="detected-head">
            <span className="block-index">02</span>
            <h3>探测结果</h3>
            <span className={`vendor-tag vendor-${probe.vendor}`}>
              <i />
              {probe.vendor_label}
            </span>
          </div>

          <div className="probe-facts">
            <div><span>TOOL</span><strong>{probe.collector}</strong></div>
            <div><span>DEVICES</span><strong>{probe.devices.length}</strong></div>
            <div><span>METRICS</span><strong>{probe.metrics.length}</strong></div>
            <div><span>DRIVER</span><strong>{probe.meta.driver || "—"}</strong></div>
          </div>

          <p className="probe-target">{probe.target_label}</p>

          <ul className="device-rows">
            {probe.devices.map((device) => {
              const snapshot = probe.sample
                ? probe.sample.devices.find((item) => item.index === device.index)
                : null;
              const metrics = (snapshot && snapshot.metrics) || {};
              const util = probe.metrics.find((metric) => metric.id === "gpu.util");
              const temp = probe.metrics.find((metric) => metric.id === "gpu.temperature");
              const power = probe.metrics.find((metric) => metric.id === "gpu.power");
              return (
                <li key={device.index}>
                  <span className="mono-index">#{device.index}</span>
                  <span className="device-name">{device.name}</span>
                  <span className="device-reading">
                    {util && metrics[util.id] != null ? `${formatMetric(metrics[util.id], util)}%` : "—"}
                    <em>·</em>
                    {temp && metrics[temp.id] != null ? `${formatMetric(metrics[temp.id], temp)}°C` : "—"}
                    <em>·</em>
                    {power && metrics[power.id] != null ? `${formatMetric(metrics[power.id], power)}W` : "—"}
                  </span>
                </li>
              );
            })}
          </ul>

          <div className="tools-line">
            <span className="tools-label">PROFILERS</span>
            {(probe.tools || []).map((tool) => (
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
            {(!probe.tools || probe.tools.length === 0) && <span className="tool-state off">none</span>}
          </div>

          <p className="signals-line">
            <span>指标</span>
            {probe.metrics.map((metric) => metric.label).join(" / ")}
          </p>
        </div>
      )}
    </section>
  );
}
