import { useEffect, useRef, useState } from "react";

const MAX_SAMPLES = 240;

/** Subscribes to a session's WebSocket stream with bounded reconnect backoff. */
export function useSessionStream(sessionId) {
  const [samples, setSamples] = useState([]);
  const [hello, setHello] = useState(null);
  const [status, setStatus] = useState(null);
  const [error, setError] = useState(null);
  const finished = useRef(false);

  useEffect(() => {
    if (!sessionId) return undefined;
    finished.current = false;
    setSamples([]);
    setHello(null);
    setStatus(null);
    setError(null);

    let disposed = false;
    let socket = null;
    let timer = null;
    let retry = 0;

    const connect = () => {
      if (disposed) return;
      const scheme = window.location.protocol === "https:" ? "wss" : "ws";
      socket = new WebSocket(
        `${scheme}://${window.location.host}/api/sessions/${sessionId}/stream`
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
          setHello(message.session);
          setSamples(message.backlog || []);
          setStatus(message.session.status);
          if (message.session.status === "stopped") finished.current = true;
        } else if (message.type === "sample") {
          setSamples((previous) => {
            const next = previous.concat(message.sample);
            return next.length > MAX_SAMPLES ? next.slice(next.length - MAX_SAMPLES) : next;
          });
        } else if (message.type === "status") {
          setStatus(message.status);
          if (message.status === "running") setError(null);
          if (message.status === "stopped") finished.current = true;
        } else if (message.type === "error") {
          setError(message.message);
          if (message.status) setStatus(message.status);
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
  }, [sessionId]);

  return { samples, hello, status, error };
}
