async function request(path, options = {}) {
  const response = await fetch(path, {
    headers: { "Content-Type": "application/json" },
    ...options,
  });
  if (!response.ok) {
    let detail = `HTTP ${response.status}`;
    try {
      const body = await response.json();
      if (body && body.detail) {
        detail = typeof body.detail === "string" ? body.detail : JSON.stringify(body.detail);
      }
    } catch (err) {
      // Non-JSON error bodies keep the status line.
    }
    throw new Error(detail);
  }
  if (response.status === 204) return null;
  return response.json();
}

export function probeTarget(target) {
  return request("/api/probe", { method: "POST", body: JSON.stringify(target) });
}

export function startSession(payload) {
  return request("/api/sessions", { method: "POST", body: JSON.stringify(payload) });
}

export function stopSession(sessionId) {
  return request(`/api/sessions/${sessionId}/stop`, { method: "POST" });
}

export function fetchHealth() {
  return request("/api/health");
}

export function exportUrl(sessionId, format) {
  return `/api/sessions/${sessionId}/export?format=${format}`;
}

export function fetchProfilerCatalog() {
  return request("/api/profilers/catalog");
}

export function probeProfilerTools(target) {
  return request("/api/profilers/tools", {
    method: "POST",
    body: JSON.stringify(target),
  });
}

export function startProfilingJob(payload) {
  return request("/api/profilers/jobs", {
    method: "POST",
    body: JSON.stringify(payload),
  });
}

export function cancelProfilingJob(jobId) {
  return request(`/api/profilers/jobs/${jobId}/cancel`, { method: "POST" });
}

export function fetchProfilingJob(jobId) {
  return request(`/api/profilers/jobs/${jobId}`);
}

export function fetchProfilingJobs() {
  return request("/api/profilers/jobs");
}
