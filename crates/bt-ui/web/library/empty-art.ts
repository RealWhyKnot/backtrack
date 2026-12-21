const SVG = "http://www.w3.org/2000/svg";

const deck = "M12 27h120v66H12zM21 19h102M21 101h102M28 27v66m88-66v66M12 42h16m-16 18h16m-16 18h16m88-36h16m-16 18h16m-16 18h16";
const reel = "M48 62h10l5-8 6 15 6-22 6 18 4-3h11M49 76h46";
const glass = "M67 71a13 13 0 1 1 0-26 13 13 0 0 1 0 26Zm10-3 12 12";

export function emptyArt(kind: "replay" | "search"): SVGSVGElement {
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", "0 0 144 120");
  svg.setAttribute("class", "empty-art");
  svg.setAttribute("aria-hidden", "true");
  for (const [shape, className] of [
    [deck, "empty-deck"],
    [kind === "replay" ? reel : glass, "empty-glyph"],
  ] as const) {
    const path = document.createElementNS(SVG, "path");
    path.setAttribute("d", shape);
    path.setAttribute("class", className);
    svg.append(path);
  }
  return svg;
}
