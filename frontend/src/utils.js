export function formatMetric(value, metric) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—";
  const unit = metric ? metric.unit : "";
  let digits = 1;
  if (unit === "%") digits = Math.abs(value) < 10 ? 1 : 0;
  else if (unit === "MHz" || unit === "MiB") digits = 0;
  else if (unit === "W" || unit === "°C") digits = 1;
  return value.toLocaleString("zh-CN", {
    minimumFractionDigits: 0,
    maximumFractionDigits: digits,
  });
}

export function formatTimestamp(ts) {
  if (!ts) return "—";
  return new Date(ts * 1000).toLocaleTimeString("zh-CN", { hour12: false });
}

export function numericValues(values) {
  return values.filter((value) => typeof value === "number" && !Number.isNaN(value));
}

export function seriesStats(values) {
  const numbers = numericValues(values);
  if (numbers.length === 0) return null;
  const min = Math.min(...numbers);
  const max = Math.max(...numbers);
  const average = numbers.reduce((sum, value) => sum + value, 0) / numbers.length;
  return { min, max, average, count: numbers.length };
}

export function defaultMetric(metrics) {
  if (!metrics || metrics.length === 0) return null;
  return metrics.find((metric) => metric.id === "gpu.util") || metrics[0];
}

export function metricValueForDevice(sample, deviceIndex, metricId) {
  if (!sample) return null;
  const device = sample.devices.find((item) => item.index === deviceIndex);
  if (!device || !device.metrics) return null;
  const value = device.metrics[metricId];
  return typeof value === "number" ? value : null;
}

export function statusLabel(status) {
  const labels = {
    running: "采集中",
    degraded: "重试中",
    error: "采集异常",
    stopped: "已停止",
    connecting: "连接中",
  };
  return labels[status] || status || "待机";
}
