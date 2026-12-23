import { useEffect, useRef } from "react";
import type { Ctx } from "../Panel";
import { NoDoc, TitleBar, Empty, useFeature, ErrorNotice } from "../Panel";
import { readsOnlyHighlight } from "../../lib/platform";
import * as I from "../../components/icons";

interface ToneResult { too_short?: boolean; tones: { name: string; confidence: number }[]; summary: string; /** The highlight in Google Docs that this is for. */ original?: string }

export function Tone({ ctx }: { ctx: Ctx }) {
  const f = useFeature<ToneResult>("tone", ["Reading your text", "Detecting tone"]);
  // Each check is a paid call: run it 2 s after typing stops, never while one is still running,
  // and never again for the same text (a call for each keystroke pause held money many times over).
  // It sends the text that it checks: without `text` the host can press Ctrl+C in Google Docs, and
  // only a button may start that. The timer ends with its text box (each box starts at version 1).
  const lastText = useRef<string | null>(null);
  useEffect(() => {
    const text = ctx.doc?.text ?? "";
    if (!ctx.doc?.active || text.trim().split(/\s+/).length < 12 || text === lastText.current) return;
    const t = window.setTimeout(() => { if (!f.loading) { lastText.current = text; f.run({ text }); } }, 2000);
    return () => window.clearTimeout(t);
  }, [ctx.doc?.id, ctx.doc?.active, ctx.doc?.version, f.loading]);
  if (!ctx.doc) return <NoDoc ctx={ctx} />;
  // Google Docs draws its text, so the box reads as empty and no check starts by itself.
  const unread = readsOnlyHighlight(ctx.doc.text);
  // The tone of the text in another app would look like the tone of the Google Docs text.
  const d = unread && f.data?.original === undefined ? null : f.data;
  return (
    <>
      <TitleBar title="Tone insights" onReload={() => f.run()} />
      <div className="panel__scroll">
        {f.loading && !d ? <div className="empty"><div className="spin" /><p style={{ marginTop: 16 }}>Detecting your tone.</p></div>
        : f.error ? <ErrorNotice ctx={ctx} error={f.error} />
        : !d || d.too_short ? (
          <Empty icon={<I.ToneWave />} title="We couldn't detect your tone yet">{unread ? `In Google Docs, highlight ${d ? "at least 12 words" : "your text"}, then press Check highlighted text.` : "Add more text to get tone insights. Tone Detector needs at least 12 words."}</Empty>
        ) : (
          <>
            <div className="tone-list">
              {d.tones.map((t, i) => (
                <div className="tone" key={t.name}><span className="dot" style={{ opacity: 1 - i * 0.3 }} />{t.name}<span className="pct">{Math.round(t.confidence * 100)}%</span></div>
              ))}
            </div>
            <p style={{ color: "var(--text-subdued)", fontSize: 15, lineHeight: 1.5, marginTop: 18 }}>{d.summary}</p>
          </>
        )}
        {unread && !f.loading && <div className="row-actions" style={{ justifyContent: "center" }}><button className="btn btn--primary" onClick={() => f.run()}>Check highlighted text</button></div>}
      </div>
    </>
  );
}
