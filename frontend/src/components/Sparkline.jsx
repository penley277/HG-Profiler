import React from "react";
import { numericValues } from "../utils.js";

export default function Sparkline({ values, colorIndex = 0, width = 150, height = 42 }) {
  const numbers = numericValues(values);
  if (numbers.length < 2) {
    return <div className="sparkline empty">采样中</div>;
  }
  const min = Math.min(...numbers);
  const max = Math.max(...numbers);
  const span = max - min;
  const stepX = width / (numbers.length - 1);
  const points = numbers.map((value, index) => {
    const x = index * stepX;
    const y = span < 1e-9 ? height / 2 : height - 4 - ((value - min) / span) * (height - 8);
    return [x, y];
  });
  const path = points
    .map(([x, y], index) => `${index === 0 ? "M" : "L"}${x.toFixed(1)},${y.toFixed(1)}`)
    .join(" ");
  const area = `${path} L${width},${height} L0,${height} Z`;
  return (
    <svg
      className={`sparkline series-${colorIndex % 6}`}
      viewBox={`0 0 ${width} ${height}`}
      width={width}
      height={height}
      aria-hidden="true"
    >
      <path className="sparkline-area" d={area} />
      <path className="sparkline-line" d={path} />
    </svg>
  );
}
