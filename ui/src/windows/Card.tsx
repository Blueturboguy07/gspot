import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { hasTauri, ipc, on } from "../lib/ipc";
import { wordDiff } from "../lib/text";
import type { Alert } from "../lib/types";

const COLORS: Record<string, string> = { correctness: "var(--correctness)", clarity: "var(--clarity)", engagement: "var(--engagement)", delivery: "var(--delivery)" };

/** The suggestion card. The host decides when it opens and where it sits (hover.rs);
 * this page draws it and reports its size, and the window takes exactly that size. */
export function Card() {
  const [alert, setAlert] = useState<Alert | null>(null);
  const ref = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!hasTauri) { ipc.getState().then((s) => setAlert(s.alerts[Number(new URLSearchParams(window.location.search).get("alert") ?? 0)] ?? null)); return; }
    // The window is hidden at this point, and a hidden page may put off its next render.
    const u = on<Alert | null>("host://card", (a) => flushSync(() => setAlert(a)));
    return () => { u.then((f) => f()); };
  }, []);

  useLayoutEffect(() => {
    if (!alert || !ref.current) return;
    const r = ref.current.getBoundingClientRect();
    ipc.cardSize(alert.id, Math.ceil(r.width), Math.ceil(r.height)).catch(() => {});
  }, [alert]);

  if (!alert) return null;
  const done = (act: Promise<unknown>) => { ipc.cardClose().catch(() => {}); act.catch(() => {}); };
  const to = alert.suggestions[0] ?? "";
  const long = to !== "" && alert.original.trim().split(/\s+/).length > 6;
  return (
    <div ref={ref} className="ul-card" onClick={() => { ipc.cardClicked().catch(() => {}); }}>
      <div className="ul-card__title"><i style={{ background: COLORS[alert.category] }} />{alert.title}</div>
      <div className="ul-card__change">
        {long
          ? wordDiff(alert.original, to).map((op, i) => op.kind === "same" ? <span key={i}>{op.text}</span> : op.kind === "del" ? <del key={i}>{op.text}</del> : <ins key={i}>{op.text}</ins>)
          : <><del>{alert.original.trim()}</del> <ins>{to.trim() === "" ? "Remove" : to}</ins></>}
      </div>
      <div className="ul-card__row">
        <button className="btn btn--primary" onClick={() => done(ipc.acceptAlert(alert.id, 0))}>Accept</button>
        <button className="btn btn--ghost" onClick={() => done(ipc.dismissAlert(alert.id))}>Dismiss</button>
      </div>
    </div>
  );
}
