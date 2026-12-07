import { useEffect, useState } from "react";
import { on } from "../lib/ipc";
import type { Geometry } from "../lib/types";

/** Draws the lines, nothing else. This window never takes the mouse; the host
 * watches the pointer and opens the card in a window of its own (Card.tsx). */
export function Underlines() {
  const [geo, setGeo] = useState<Geometry>({ origin_x: 0, origin_y: 0, width: 0, height: 0, rects: [] });
  const [open, setOpen] = useState<string | null>(null);

  useEffect(() => {
    const u1 = on<Geometry>("host://geometry", setGeo);
    const u2 = on<string | null>("host://open", setOpen);
    return () => { u1.then((f) => f()); u2.then((f) => f()); };
  }, []);

  return (
    <div className="ul-layer">
      {[...geo.rects.filter((r) => r.sentence), ...geo.rects.filter((r) => !r.sentence)].map((r, i) => (
        <div key={r.id + i} className="ul" style={{ left: r.x, top: r.y + r.h - (r.sentence ? 1 : 2), width: r.w, background: r.color, opacity: open === r.id ? 1 : r.sentence ? 0.55 : 0.9 }} />
      ))}
    </div>
  );
}
