import React, { useEffect, useState } from "react";
import DeviceTable from "./DeviceTable.jsx";
import LineChart from "./LineChart.jsx";
import Sparkline from "./Sparkline.jsx";
import { defaultMetric, formatMetric, metricValueForDevice, statusLabel } from "../utils.js";

function numeric(value) {
  return typeof value === "number" && !Number.isNaN(value) ? value : null;
}

export default function Dashboard({ session, stream, onStop, stopping }) {
  const info = stream.hello || session;
  const [deviceIndex, setDeviceIndex] = useState(null);
  const [metricId, setMetricId] = useState(null);

  useEffect(() => {
    if (!info.devices.some((device) => device.index === deviceIndex)) {
      setDeviceIndex(info.devices.length > 0 ? info.devices[0].index : null);
    }
  }, [info.devices, deviceIndex]);

  useEffect(() => {
    if (!info.metrics.some((metric) => metric.id === metricId)) {
      const fallback = defaultMetric(info.metrics);
      setMetricId(fallback ? fallback.id : null);
    }
  }, [info.metrics, metricId]);

  const status = stream.status || info.status;
  const live = status !== "stopped";
  const samples = stream.samples;
  const latest = samples.length > 0 ? samples[samples.length - 1] : info.latest;
  const device =
    info.devices.find((item) => item.index === deviceIndex) || info.devices[0] || null;
  const metric =
    info.metrics.find((item) => item.id === metricId) || defaultMetric(info.metrics);
  const warning = stream.error || info.last_error;

  const snapshot = latest && device
    ? latest.devices.find((entry) => entry.index === device.index)
    : null;
  const values = (snapshot && snapshot.metrics) || {};
  const metricDef = (id) => info.metrics.find((item) => item.id === id);

  const seriesFor = (id) =>
    device ? samples.map((sample) => metricValueForDevice(sample, device.index, id)) : [];

  const memorySeries = device
    ? samples.map((sample) => {
        const entry = sample.devices.find((item) => item.index === device.index);
        const metrics = (entry && entry.metrics) || {};
        const percent = numeric(metrics["gpu.memory.util"]);
        if (percent !== null) return percent;
        const used = numeric(metrics["gpu.memory.used"]);
        const total = numeric(metrics["gpu.memory.total"]);
        return used !== null && total ? (used / total) * 100 : null;
      })
    : [];

  const memoryUsed = numeric(values["gpu.memory.used"]);
  const memoryTotal = numeric(values["gpu.memory.total"]);
  let memoryPercent = numeric(values["gpu.memory.util"]);
  if (memoryPercent === null && memoryUsed !== null && memoryTotal) {
    memoryPercent = (memoryUsed / memoryTotal) * 100;
  }

  const primary = [
    {
      code: "UTIL",
      label: "设备利用率",
      value: numeric(values["gpu.util"]),
      unit: "%",
      sub: probeName(info.vendor, "compute"),
      series: seriesFor("gpu.util"),
      color: 0,
    },
    {
      code: "MEM",
      label: "显存占用",
      value: memoryPercent,
      unit: "%",
      sub:
        memoryUsed !== null && memoryTotal !== null
          ? `${formatMetric(memoryUsed, metricDef("gpu.memory.used"))} / ${formatMetric(memoryTotal, metricDef("gpu.memory.total"))} MiB`
          : "—",
      series: memorySeries,
      color: 1,
    },
    {
      code: "TEMP",
      label: "核心温度",
      value: numeric(values["gpu.temperature"]),
      unit: "°C",
      sub: "sensor",
      series: seriesFor("gpu.temperature"),
      color: 2,
    },
    {
      code: "PWR",
      label: "实时功耗",
      value: numeric(values["gpu.power"]),
      unit: "W",
      sub:
        numeric(values["gpu.power.limit"]) !== null
          ? `limit ${formatMetric(values["gpu.power.limit"], metricDef("gpu.power.limit"))} W`
          : "instant",
      series: seriesFor("gpu.power"),
      color: 3,
    },
  ];

  const primaryIds = new Set(["gpu.util", "gpu.memory.util", "gpu.temperature", "gpu.power"]);
  const secondary = info.metrics.filter((item) => !primaryIds.has(item.id));

  return (
    <section className="dashboard">
      <header className="session-head">
        <div className="session-title">
          <span className="kicker">SESSION / {info.id}</span>
          <h1>{info.label || `${info.vendor_label} 采样`}</h1>
          <div className="session-meta">
            <span className={`vendor-tag vendor-${info.vendor}`}>
              <i />
              {info.vendor_label}
            </span>
            <span>{info.target_label}</span>
            <span>INTERVAL {info.interval_s}s</span>
            <span>{samples.length} PTS</span>
          </div>
        </div>
        <div className="session-actions">
          <span className={`live-state state-${status}`}>
            <i />
            {statusLabel(status)}
          </span>
          <a className="text-action" href={`/api/sessions/${info.id}/export?format=csv`}>
            CSV ↓
          </a>
          <a className="text-action" href={`/api/sessions/${info.id}/export?format=json`}>
            JSON ↓
          </a>
          <button
            type="button"
            className="btn danger"
            onClick={onStop}
            disabled={!live || stopping}
          >
            {stopping ? "停止中…" : "停止采样"}
          </button>
        </div>
      </header>

      {warning && (
        <div className="console-strip warning" role="status">
          <span className="strip-tag">WARN</span>
          <p>{warning}</p>
        </div>
      )}

      {info.meta && Object.keys(info.meta).length > 0 && (
        <div className="meta-line">
          {Object.entries(info.meta).map(([key, value]) => (
            <span key={key}>
              {key.toUpperCase()} <strong>{value}</strong>
            </span>
          ))}
          <span>COLLECTOR <strong>{info.collector}</strong></span>
        </div>
      )}

      <div className="device-tabs" role="tablist" aria-label="选择设备">
        {info.devices.map((item) => (
          <button
            key={item.index}
            type="button"
            role="tab"
            aria-selected={device && item.index === device.index}
            className={device && item.index === device.index ? "active" : ""}
            onClick={() => setDeviceIndex(item.index)}
          >
            <span className="tab-index">#{item.index}</span>
            {item.name}
            {item.detail && <small>{item.detail}</small>}
          </button>
        ))}
      </div>

      {device ? (
        <div className="readout">
          {primary.map((item) => (
            <article className="readout-cell" key={item.code}>
              <header>
                <span className="readout-code">{item.code}</span>
                <span className="readout-label">{item.label}</span>
              </header>
              <div className="readout-value">
                {item.value === null ? "—" : formatMetric(item.value, { unit: item.unit })}
                <small>{item.unit}</small>
              </div>
              <div className="readout-sub">{item.sub}</div>
              <Sparkline values={item.series} colorIndex={item.color} height={30} />
            </article>
          ))}
        </div>
      ) : (
        <p className="empty-note">没有可显示的设备。</p>
      )}

      <div className="data-split">
        <section className="trace-panel">
          <header className="trace-head">
            <div>
              <span className="kicker">TIMELINE</span>
              <h2>{metric ? metric.label : "关键指标"}</h2>
            </div>
            <div className="trace-tools">
              <span className="mono-note">{Math.min(samples.length, 150)} PTS</span>
              <label className="select-field">
                <span>指标</span>
                <select
                  value={metric ? metric.id : ""}
                  onChange={(event) => setMetricId(event.target.value)}
                >
                  {info.metrics.map((item) => (
                    <option key={item.id} value={item.id}>
                      {item.label} · {item.unit}
                    </option>
                  ))}
                </select>
              </label>
            </div>
          </header>
          <LineChart samples={samples} metric={metric} devices={info.devices} />
        </section>

        <aside className="telemetry-panel">
          <header className="telemetry-head">
            <span className="kicker">SECONDARY</span>
            <h2>其他读数</h2>
            {latest && (
              <span className="mono-note">
                {new Date(latest.ts * 1000).toLocaleTimeString("en-GB", { hour12: false })}
              </span>
            )}
          </header>
          <div className="telemetry-list">
            {secondary.map((item) => {
              const value = numeric(values[item.id]);
              const percent = item.unit === "%" && value !== null;
              return (
                <div className="telemetry-row" key={item.id}>
                  <span className="t-label">
                    {item.label}
                    <em>{item.id.replace("gpu.", "").split(".").join(" / ").toUpperCase()}</em>
                  </span>
                  <span className="t-value">
                    {formatMetric(value, item)}
                    <small>{item.unit}</small>
                  </span>
                  {percent && (
                    <span className="t-meter" aria-hidden="true">
                      <i style={{ width: `${Math.max(0, Math.min(100, value))}%` }} />
                    </span>
                  )}
                </div>
              );
            })}
          </div>
        </aside>
      </div>

      <section className="table-section">
        <header className="table-head">
          <div>
            <span className="kicker">MATRIX</span>
            <h2>全设备读数</h2>
          </div>
          <span className="mono-note">
            {latest
              ? `SAMPLE ${new Date(latest.ts * 1000).toLocaleTimeString("en-GB", { hour12: false })}`
              : "WAITING"}
          </span>
        </header>
        <DeviceTable devices={info.devices} metrics={info.metrics} sample={latest} />
      </section>
    </section>
  );
}

function probeName(vendor, kind) {
  if (kind !== "compute") return "";
  if (vendor === "ascend") return "AICore";
  if (vendor === "hygon") return "CU";
  return "SM";
}
