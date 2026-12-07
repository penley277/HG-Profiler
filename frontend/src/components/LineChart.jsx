import React from "react";
import { formatMetric, formatTimestamp, metricValueForDevice } from "../utils.js";

const W = 900;
const H = 300;
const MARGIN = { top: 18, right: 18, bottom: 30, left: 62 };

export function pointsForDevice(samples, deviceIndex, metricId) {
  return samples
    .map((sample) => ({ ts: sample.ts, value: metricValueForDevice(sample, deviceIndex, metricId) }))
    .filter((point) => typeof point.value === "number");
}

export default function LineChart({ samples, metric, devices }) {
  if (!metric || !devices || devices.length === 0) {
    return <div className="chart-empty">等待采样数据…</div>;
  }
  const recent = samples.slice(-150);
  const series = devices
    .map((device, index) => ({
      device,
      values: pointsForDevice(recent, device.index, metric.id),
      colorIndex: index,
    }))
    .filter((item) => item.values.length > 0);

  if (series.length === 0) {
    return <div className="chart-empty">暂无可绘制的 {metric.label} 数据</div>;
  }

  const all = series.flatMap((item) => item.values.map((point) => point.value));
  let min = Math.min(...all);
  let max = Math.max(...all);
  if (metric.unit === "%") {
    min = Math.min(0, min);
    max = Math.max(100, max);
  } else {
    const padding = (max - min) * 0.12 || Math.max(Math.abs(max) * 0.1, 1);
    min -= padding;
    max += padding;
    if (min < 0 && all.every((value) => value >= 0)) min = 0;
  }

  const timestamps = series.flatMap((item) => item.values.map((point) => point.ts));
  const t0 = Math.min(...timestamps);
  const t1 = Math.max(...timestamps);
  const spanT = t1 - t0 || 1;
  const plotW = W - MARGIN.left - MARGIN.right;
  const plotH = H - MARGIN.top - MARGIN.bottom;
  const x = (ts) => MARGIN.left + ((ts - t0) / spanT) * plotW;
  const y = (value) =>
    MARGIN.top + (1 - (value - min) / (max - min || 1)) * plotH;

  const yTicks = [0, 0.25, 0.5, 0.75, 1].map((ratio) => min + (max - min) * ratio);
  const ticksT = t0 === t1 ? [t0] : [t0, t0 + spanT / 2, t1];

  return (
    <div className="chart-block">
      <svg
        className="line-chart"
        viewBox={`0 0 ${W} ${H}`}
        role="img"
        aria-label={`${metric.label} 时序曲线`}
      >
        {yTicks.map((tick, index) => {
          const lineY = y(tick);
          return (
            <g key={`y-${index}`}>
              <line
                className="chart-grid"
                x1={MARGIN.left}
                x2={W - MARGIN.right}
                y1={lineY}
                y2={lineY}
              />
              <text className="chart-axis" x={MARGIN.left - 10} y={lineY + 4} textAnchor="end">
                {formatMetric(tick, metric)}
              </text>
            </g>
          );
        })}
        {ticksT.map((ts, index) => (
          <g key={`x-${index}`}>
            <line
              className="chart-grid vertical"
              x1={x(ts)}
              x2={x(ts)}
              y1={MARGIN.top}
              y2={MARGIN.top + plotH}
            />
            <text
              className="chart-axis"
              x={x(ts)}
              y={H - 8}
              textAnchor={index === 0 ? "start" : index === ticksT.length - 1 ? "end" : "middle"}
            >
              {formatTimestamp(ts)}
            </text>
          </g>
        ))}
        {series.map(({ device, values, colorIndex }) => {
          const path = values
            .map((point, index) => `${index === 0 ? "M" : "L"}${x(point.ts).toFixed(1)},${y(point.value).toFixed(1)}`)
            .join(" ");
          const last = values[values.length - 1];
          return (
            <g key={device.index} className={`series-${colorIndex % 6}`}>
              <path className="chart-line" d={path} vectorEffect="non-scaling-stroke" />
              <circle className="chart-dot" cx={x(last.ts)} cy={y(last.value)} r={3} />
            </g>
          );
        })}
      </svg>
      <div className="chart-legend">
        {series.map(({ device, values, colorIndex }) => (
          <span key={device.index} className="legend-item">
            <i className={`legend-dot series-${colorIndex % 6}`} />
            <span className="legend-name">{device.name}</span>
            <span className="legend-value">
              {formatMetric(values[values.length - 1].value, metric)}
              {metric.unit}
            </span>
          </span>
        ))}
      </div>
    </div>
  );
}
