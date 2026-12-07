import React from "react";
import { formatMetric } from "../utils.js";

export default function DeviceTable({ devices, metrics, sample }) {
  if (!devices || devices.length === 0) return null;
  return (
    <div className="table-wrap">
      <table className="data-table">
        <thead>
          <tr>
            <th className="sticky-col">设备 / DEVICE</th>
            {metrics.map((metric) => (
              <th key={metric.id} title={metric.description}>
                {metric.label}
                <span className="th-unit">{metric.unit}</span>
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {devices.map((device) => {
            const snapshot = sample
              ? sample.devices.find((item) => item.index === device.index)
              : null;
            const values = (snapshot && snapshot.metrics) || {};
            return (
              <tr key={device.index}>
                <th scope="row" className="sticky-col">
                  <span className="row-name">{device.name}</span>
                  <span className="row-sub">
                    #{device.index}
                    {device.detail ? ` · ${device.detail}` : ""}
                  </span>
                </th>
                {metrics.map((metric) => (
                  <td key={metric.id} className={values[metric.id] == null ? "muted" : ""}>
                    {formatMetric(values[metric.id], metric)}
                  </td>
                ))}
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
