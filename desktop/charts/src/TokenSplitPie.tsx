import { useMemo, useState } from "react";
import PieChart from "@/components/charts/pie-chart";
import PieCenter from "@/components/charts/pie-center";
import PieSlice from "@/components/charts/pie-slice";

function fmtTokens(value: number): string {
  const n = Number(value) || 0;
  if (Math.abs(n) >= 1e9) return `${(n / 1e9).toFixed(2)}B`;
  if (Math.abs(n) >= 1e6) return `${(n / 1e6).toFixed(2)}M`;
  if (Math.abs(n) >= 1e3) return `${(n / 1e3).toFixed(1)}K`;
  return String(Math.round(n));
}

export default function TokenSplitPie({
  input,
  cache,
  output,
  layout = "row",
}: {
  input: number;
  cache: number;
  output: number;
  layout?: "row" | "stacked";
}) {
  const [hovered, setHovered] = useState<number | null>(null);

  const slices = useMemo(
    () =>
      [
        { label: "输入", value: Number(input) || 0, color: "var(--aa-split-input)" },
        { label: "缓存", value: Number(cache) || 0, color: "var(--aa-split-cache)" },
        { label: "输出", value: Number(output) || 0, color: "var(--aa-split-output)" },
      ].filter((slice) => slice.value > 0),
    [input, cache, output]
  );

  const total = useMemo(
    () => slices.reduce((sum, slice) => sum + slice.value, 0),
    [slices]
  );

  if (!total) {
    return (
      <p className="muted small" style={{ marginTop: 14 }}>
        暂无 Token 明细
      </p>
    );
  }

  return (
    <div className={`aa-split${layout === "stacked" ? " is-stacked" : ""}`}>
      <div className="aa-split-pie">
        <PieChart
          data={slices}
          size={112}
          innerRadius={31}
          padAngle={0.04}
          cornerRadius={5}
          hoverOffset={4}
          hoveredIndex={hovered}
          onHoverChange={setHovered}
        >
          {slices.map((slice, index) => (
            <PieSlice key={slice.label} index={index} hoverEffect="grow" />
          ))}
          <PieCenter defaultLabel="">
            {({ value, label, isHovered }) => (
              <div className="aa-pie-center">
                <span className="aa-pie-center-value">{fmtTokens(value)}</span>
                {isHovered && label ? (
                  <span className="aa-pie-center-label">{label}</span>
                ) : null}
              </div>
            )}
          </PieCenter>
        </PieChart>
      </div>
      <div className="aa-split-legend">
        {slices.map((slice, index) => {
          const share = Math.round((slice.value / total) * 100);
          return (
            <div
              key={slice.label}
              className={`aa-split-row${hovered === index ? " is-hovered" : ""}`}
              onMouseEnter={() => setHovered(index)}
              onMouseLeave={() => setHovered(null)}
            >
              <span className="aa-split-name">
                <span
                  className="aa-split-dot"
                  style={{ background: slice.color }}
                />
                {slice.label}
              </span>
              <span className="aa-split-val">
                {fmtTokens(slice.value)} · {share}%
              </span>
            </div>
          );
        })}
      </div>
    </div>
  );
}
