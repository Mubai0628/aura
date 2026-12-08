import { mix, parseColor, rgba } from './raster';

/** The three tones of a ball lit from the upper left. */
export interface Tones {
  readonly face: number;
  readonly light: number;
  readonly shade: number;
}

export interface Palette {
  readonly background: number;
  readonly dots: number;
  readonly ring: number;
  readonly shadow: number;
  readonly global: Tones;
  readonly project: Tones;
  readonly workspace: Tones;
  readonly pending: Tones;
  readonly dim: number;
  /** Automatic lines, from the weakest to the strongest. */
  readonly automatic: readonly [number, number, number];
  readonly explicit: number;
  readonly changed: number;
  readonly conflict: number;
  readonly highlight: number;
  readonly preview: number;
  /** The light running along the lines. */
  readonly gleam: number;
  readonly ink: string;
  readonly paper: string;
  readonly faded: string;
}

const brightness = (color: number) =>
  (color & 255) + ((color >>> 8) & 255) + ((color >>> 16) & 255);

/** A ball's tones; the brighter of the two others is its lit side, in dark themes too. */
function tones(face: number, one: number, other: number): Tones {
  const [light, shade] = brightness(one) > brightness(other) ? [one, other] : [other, one];
  return { face, light, shade };
}

/** The canvas's colours from the window's tokens, so a theme reaches it too. */
export function palette(element: Element): Palette {
  const style = getComputedStyle(element);
  const text = (name: string, fallback: string) => style.getPropertyValue(name).trim() || fallback;
  const read = (name: string, fallback: number) => parseColor(text(name, ''), fallback);
  const background = read('--canvas', rgba(255, 255, 255));
  const ink = read('--ink', rgba(28, 28, 27));
  const accent = read('--accent', rgba(42, 42, 40));
  const strong = read('--line-strong', rgba(203, 203, 199));
  const surface = read('--surface', rgba(255, 255, 255));
  const warm = read('--warning-dot', rgba(181, 138, 58));
  return {
    background,
    dots: mix(background, strong, 0.55),
    ring: ink,
    shadow: read('--pixel-shadow', rgba(218, 218, 214)),
    global: tones(read('--surface-muted', rgba(244, 244, 242)), surface, strong),
    project: tones(
      read('--control-line', rgba(189, 189, 184)),
      read('--surface-selected', rgba(232, 232, 229)),
      read('--faint', rgba(138, 138, 134)),
    ),
    workspace: tones(accent, mix(accent, surface, 0.55), mix(accent, ink, 0.9)),
    pending: tones(
      read('--warning-soft', rgba(246, 239, 224)),
      surface,
      read('--warning-line', rgba(227, 211, 174)),
    ),
    dim: read('--line-soft', rgba(237, 237, 234)),
    automatic: [
      read('--line', rgba(227, 227, 224)),
      strong,
      read('--idle-dot', rgba(169, 169, 164)),
    ],
    explicit: warm,
    changed: read('--danger-dot', rgba(176, 72, 72)),
    conflict: read('--danger', rgba(158, 58, 58)),
    highlight: accent,
    preview: warm,
    gleam: warm,
    ink: text('--ink', '#1c1c1b'),
    paper: text('--canvas', '#ffffff'),
    faded: text('--line-strong', '#cbcbc7'),
  };
}
