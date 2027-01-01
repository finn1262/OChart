// tests/chart/mock-canvas.ts
function assertFinite(a, b = 0, c = 0, d = 0, e = 0, f = 0) {
  if (!Number.isFinite(a) || !Number.isFinite(b) || !Number.isFinite(c) || !Number.isFinite(d) || !Number.isFinite(e) || !Number.isFinite(f)) {
    throw new Error("Non-finite canvas coordinate");
  }
}
var MockDrawContext = class {
  fillStyle = "#000";
  strokeStyle = "#000";
  lineWidth = 1;
  font = "11px monospace";
  textAlign = "left";
  textBaseline = "alphabetic";
  globalAlpha = 1;
  ops = 0;
  texts = [];
  clearRect(x, y, w, h) {
    assertFinite(x, y, w, h);
    this.ops++;
  }
  fillRect(x, y, w, h) {
    assertFinite(x, y, w, h);
    this.ops++;
  }
  strokeRect(x, y, w, h) {
    assertFinite(x, y, w, h);
    this.ops++;
  }
  beginPath() {
    this.ops++;
  }
  closePath() {
    this.ops++;
  }
  moveTo(x, y) {
    assertFinite(x, y);
    this.ops++;
  }
  lineTo(x, y) {
    assertFinite(x, y);
    this.ops++;
  }
  arc(x, y, r, a0, a1) {
    assertFinite(x, y, r, a0, a1);
    this.ops++;
  }
  rect(x, y, w, h) {
    assertFinite(x, y, w, h);
    this.ops++;
  }
  clip() {
    this.ops++;
  }
  stroke() {
    this.ops++;
  }
  fill() {
    this.ops++;
  }
  save() {
    this.ops++;
  }
  restore() {
    this.ops++;
  }
  setLineDash(_segments) {
    this.ops++;
  }
  fillText(text, x, y) {
    assertFinite(x, y);
    this.texts.push(text);
    this.ops++;
  }
  measureText(text) {
    return { width: text.length * 6 };
  }
  setTransform(a, b, c, d, e, f) {
    assertFinite(a, b, c, d, e, f);
  }
};
var MockRenderSurface = class {
  context = new MockDrawContext();
  cssWidth;
  cssHeight;
  constructor(width, height) {
    this.cssWidth = width;
    this.cssHeight = height;
  }
  resize(width, height, _dpr) {
    this.cssWidth = width;
    this.cssHeight = height;
  }
};
export {
  MockDrawContext,
  MockRenderSurface
};
