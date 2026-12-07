import { useEffect, useRef, useState } from "react";

/** Subscribes to a profiling job; the job continues on the server if the tab closes. */
export function useProfilingJob(jobId) {
  const [job, setJob] = useState(null);
  const [error, setError] = useState(null);
  const finished = useRef(false);

  useEffect(() => {
    if (!jobId) return undefined;
    finished.current = false;
    setJob(null);
    setError(null);

    let disposed = false;
    let socket = null;
    let timer = null;
    let retry = 0;

    const connect = () => {
      if (disposed) return;
      const scheme = window.location.protocol === "https:" ? "wss" : "ws";
      socket = new WebSocket(
        `${scheme}://${window.location.host}/api/profilers/jobs/${jobId}/stream`
      );
      socket.onopen = () => {
        retry = 0;
      };
      socket.onmessage = (event) => {
        let message;
        try {
          message = JSON.parse(event.data);
        } catch (err) {
          return;
        }
        if (message.type === "hello") {
          setJob(message.job);
          if (message.job.status !== "running") finished.current = true;
        } else if (message.type === "progress") {
          setJob((previous) =>
            previous
              ? { ...previous, status: message.status, stage: message.stage }
              : previous
          );
        } else if (message.type === "done") {
          setJob(message.job);
          finished.current = true;
        } else if (message.type === "status") {
          if (message.status !== "running") finished.current = true;
        } else if (message.type === "error") {
          setError(message.message);
        }
      };
      socket.onclose = () => {
        if (disposed || finished.current) return;
        const delay = Math.min(1000 * Math.pow(2, retry), 8000);
        retry += 1;
        timer = setTimeout(connect, delay);
      };
      socket.onerror = () => {
        if (socket) socket.close();
      };
    };

    connect();
    return () => {
      disposed = true;
      clearTimeout(timer);
      if (socket) socket.close();
    };
  }, [jobId]);

  return { job, error };
}
