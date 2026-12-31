export function contrast(text: string, surface: string) {
  const linear = (color: string) => {
    const channels = color
      .match(/[\d.]+/gu)!
      .slice(0, 3)
      .map(Number)
      .map((n) => n / 255)
      .map((x) => (x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4));
    return channels[0]! * 0.2126 + channels[1]! * 0.7152 + channels[2]! * 0.0722;
  };
  const a = linear(text);
  const b = linear(surface);
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}
