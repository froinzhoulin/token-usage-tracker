// 生成 1024x1024 应用图标（无第三方依赖，纯 JS 光栅化）。
// 设计：靛蓝→紫罗兰圆角底 + 白色闪电（与标题栏品牌标一致）+ 三根递增用量条。
// 用法: node scripts/gen-icon.mjs [输出路径]
// 产物: 默认 src-tauri/icons/app-icon.png，可被 `npx tauri icon` 用作源图。
import { deflateSync } from 'node:zlib'
import { writeFileSync, mkdirSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const SIZE = 1024
const __dirname = dirname(fileURLToPath(import.meta.url))
const outPath = resolve(process.argv[2] ?? resolve(__dirname, '../src-tauri/icons/app-icon.png'))

// ---- minimal PNG writer ----
const crcTable = (() => {
  const t = new Uint32Array(256)
  for (let n = 0; n < 256; n++) {
    let c = n
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1
    t[n] = c >>> 0
  }
  return t
})()

function crc32(buf) {
  let c = 0xffffffff
  for (let i = 0; i < buf.length; i++) c = crcTable[(c ^ buf[i]) & 0xff] ^ (c >>> 8)
  return (c ^ 0xffffffff) >>> 0
}

function chunk(type, data) {
  const len = Buffer.alloc(4)
  len.writeUInt32BE(data.length)
  const typeBuf = Buffer.from(type, 'ascii')
  const crcBuf = Buffer.alloc(4)
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])))
  return Buffer.concat([len, typeBuf, data, crcBuf])
}

function writePng(path, rgba, size) {
  const ihdr = Buffer.alloc(13)
  ihdr.writeUInt32BE(size, 0)
  ihdr.writeUInt32BE(size, 4)
  ihdr[8] = 8 // bit depth
  ihdr[9] = 6 // color type RGBA
  // raw scanlines with filter byte 0
  const stride = size * 4
  const raw = Buffer.alloc((stride + 1) * size)
  for (let y = 0; y < size; y++) {
    raw[y * (stride + 1)] = 0
    rgba.copy(raw, y * (stride + 1) + 1, y * stride, (y + 1) * stride)
  }
  const png = Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', ihdr),
    chunk('IDAT', deflateSync(raw, { level: 9 })),
    chunk('IEND', Buffer.alloc(0)),
  ])
  mkdirSync(dirname(path), { recursive: true })
  writeFileSync(path, png)
  console.log(`icon written: ${path} (${png.length} bytes)`)
}

// ---- math helpers ----
const clamp01 = (v) => (v < 0 ? 0 : v > 1 ? 1 : v)
const mix = (a, b, t) => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]

/** 圆角矩形有符号距离；负值在内部 */
function sdRoundRect(px, py, left, top, right, bottom, r) {
  const cx = (left + right) / 2
  const cy = (top + bottom) / 2
  const hx = (right - left) / 2 - r
  const hy = (bottom - top) / 2 - r
  const qx = Math.abs(px - cx) - hx
  const qy = Math.abs(py - cy) - hy
  return Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - r
}

/** 矩形圆角覆盖率(解析抗锯齿) */
function rectCoverage(px, py, left, top, right, bottom, r) {
  return clamp01(0.5 - sdRoundRect(px, py, left, top, right, bottom, r))
}

function pointInPoly(px, py, poly) {
  let inside = false
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    const xi = poly[i][0]
    const yi = poly[i][1]
    const xj = poly[j][0]
    const yj = poly[j][1]
    const cross = yi > py !== yj > py && px < ((xj - xi) * (py - yi)) / (yj - yi) + xi
    if (cross) inside = !inside
  }
  return inside
}

/** 可分离盒式模糊（三次迭代逼近高斯） */
function boxBlur(src, size, radius) {
  const tmp = new Float32Array(size * size)
  const win = radius * 2 + 1
  for (let pass = 0; pass < 3; pass++) {
    for (let y = 0; y < size; y++) {
      const row = y * size
      let sum = 0
      for (let x = -radius; x <= radius; x++) sum += x >= 0 && x < size ? src[row + x] : 0
      for (let x = 0; x < size; x++) {
        tmp[row + x] = sum / win
        const addX = x + radius + 1
        const subX = x - radius
        if (addX < size) sum += src[row + addX]
        if (subX >= 0) sum -= src[row + subX]
      }
    }
    for (let x = 0; x < size; x++) {
      let sum = 0
      for (let y = -radius; y <= radius; y++) sum += y >= 0 && y < size ? tmp[y * size + x] : 0
      for (let y = 0; y < size; y++) {
        src[y * size + x] = sum / win
        const addY = y + radius + 1
        const subY = y - radius
        if (addY < size) sum += tmp[addY * size + x]
        if (subY >= 0) sum -= tmp[subY * size + x]
      }
    }
  }
  return src
}

// ---- design geometry (1024 x 1024) ----
// 圆角底
const BG = { left: 28, top: 28, right: 996, bottom: 996, radius: 232 }

// 白色闪电（Lucide Zap 轮廓放大居中）
const BOLT_SCALE = 23
const BOLT_DX = 236
const BOLT_DY = 104
const BOLT = [
  [13, 2],
  [3, 14],
  [12, 14],
  [11, 22],
  [21, 10],
  [12, 10],
].map(([x, y]) => [x * BOLT_SCALE + BOLT_DX, y * BOLT_SCALE + BOLT_DY])

// 三根递增用量条
const BAR_W = 84
const BAR_GAP = 38
const BAR_BOTTOM = 856
const BARS = [
  { height: 84, top0: [255, 255, 255], top1: [255, 255, 255], bottom0: [255, 255, 255], bottom1: [255, 255, 255], alpha: 0.55 },
  { height: 136, top0: [255, 255, 255], top1: [255, 255, 255], bottom0: [255, 255, 255], bottom1: [255, 255, 255], alpha: 0.8 },
  { height: 192, top0: [134, 239, 172], top1: [52, 211, 153], bottom0: [52, 211, 153], bottom1: [16, 185, 129], alpha: 1 },
].map((bar, idx) => ({
  ...bar,
  left: 512 - (BAR_W * 3 + BAR_GAP * 2) / 2 + idx * (BAR_W + BAR_GAP),
  right: 512 - (BAR_W * 3 + BAR_GAP * 2) / 2 + idx * (BAR_W + BAR_GAP) + BAR_W,
  top: BAR_BOTTOM - bar.height,
  bottom: BAR_BOTTOM,
  radius: 34,
}))

// ---- masks ----
const iconMask = new Float32Array(SIZE * SIZE)
const boltMask = new Float32Array(SIZE * SIZE)
const barMasks = BARS.map(() => new Float32Array(SIZE * SIZE))
const barsUnion = new Float32Array(SIZE * SIZE)

const SUB = 3 // 多边形 3x3 超采样
for (let y = 0; y < SIZE; y++) {
  for (let x = 0; x < SIZE; x++) {
    const idx = y * SIZE + x
    const px = x + 0.5
    const py = y + 0.5
    iconMask[idx] = clamp01(0.5 - sdRoundRect(px, py, BG.left, BG.top, BG.right, BG.bottom, BG.radius))
    // 闪电覆盖率（超采样）
    let hit = 0
    for (let sy = 0; sy < SUB; sy++) {
      for (let sx = 0; sx < SUB; sx++) {
        const sxPos = x + (sx + 0.5) / SUB
        const syPos = y + (sy + 0.5) / SUB
        if (pointInPoly(sxPos, syPos, BOLT)) hit += 1
      }
    }
    boltMask[idx] = hit / (SUB * SUB)
    // 条形
    let union = 0
    for (let b = 0; b < BARS.length; b++) {
      const bar = BARS[b]
      const cov = rectCoverage(px, py, bar.left, bar.top, bar.right, bar.bottom, bar.radius)
      barMasks[b][idx] = cov
      if (cov > union) union = cov
    }
    barsUnion[idx] = union
  }
}

// 阴影：闪电与条形各自做高斯近似模糊
const boltShadow = boxBlur(Float32Array.from(boltMask), SIZE, 24)
const barsShadow = boxBlur(Float32Array.from(barsUnion), SIZE, 18)

// ---- background + compositing ----
const rgba = Buffer.alloc(SIZE * SIZE * 4)
const gradStart = [120, 60]
const gradEnd = [904, 964]
const gradDX = gradEnd[0] - gradStart[0]
const gradDY = gradEnd[1] - gradStart[1]
const gradLen2 = gradDX * gradDX + gradDY * gradDY
const stops = [
  [0.0, [67, 56, 202]], // #4338ca
  [0.45, [99, 102, 241]], // #6366f1
  [1.0, [142, 45, 226]], // #8e2de2
]

function gradientColor(t) {
  let i = 0
  while (i < stops.length - 2 && t > stops[i + 1][0]) i++
  const [t0, c0] = stops[i]
  const [t1, c1] = stops[i + 1]
  return mix(c0, c1, clamp01((t - t0) / (t1 - t0)))
}

const SHADOW_COLOR = [24, 14, 74]

for (let y = 0; y < SIZE; y++) {
  for (let x = 0; x < SIZE; x++) {
    const idx = y * SIZE + x
    const px = x + 0.5
    const py = y + 0.5

    // 1) 对角渐变底
    const t = clamp01(((px - gradStart[0]) * gradDX + (py - gradStart[1]) * gradDY) / gradLen2)
    let c = gradientColor(t)

    // 2) 左上柔光
    const dLight = Math.hypot(px - 230, py - 140)
    c = mix(c, [255, 255, 255], Math.pow(clamp01(1 - dLight / 640), 2) * 0.28)
    // 3) 右下暗角
    const dDark = Math.hypot(px - 860, py - 960)
    c = mix(c, [28, 14, 88], Math.pow(clamp01(1 - dDark / 680), 2) * 0.32)
    // 4) 闪电背后的柔光
    const dGlow = Math.hypot(px - 512, py - 420)
    c = mix(c, [255, 255, 255], Math.pow(clamp01(1 - dGlow / 430), 2) * 0.15)
    // 5) 圆角边缘内高光
    const sd = sdRoundRect(px, py, BG.left, BG.top, BG.right, BG.bottom, BG.radius)
    if (sd < 0 && sd > -8) c = mix(c, [255, 255, 255], (1 + sd / 8) * 0.12)

    // 6) 阴影（向下偏移）
    const boltSh = y >= 18 ? boltShadow[(y - 18) * SIZE + x] * 0.42 : 0
    const barsSh = y >= 12 ? barsShadow[(y - 12) * SIZE + x] * 0.3 : 0
    const sh = Math.min(1, Math.max(boltSh, barsSh))
    c = mix(c, SHADOW_COLOR, sh)

    // 7) 用量条
    for (let b = 0; b < BARS.length; b++) {
      const cov = barMasks[b][idx]
      if (cov <= 0) continue
      const bar = BARS[b]
      const bt = clamp01((py - bar.top) / (bar.bottom - bar.top))
      const colorTop = mix(bar.top0, bar.top1, (px - bar.left) / (bar.right - bar.left))
      const colorBottom = mix(bar.bottom0, bar.bottom1, (px - bar.left) / (bar.right - bar.left))
      c = mix(c, mix(colorTop, colorBottom, bt), cov * bar.alpha)
    }

    // 8) 闪电
    const bm = boltMask[idx]
    if (bm > 0) {
      const bt = clamp01((py - 150) / (610 - 150))
      const boltColor = mix([255, 255, 255], [228, 224, 255], bt)
      c = mix(c, boltColor, bm)
    }

    const alpha = iconMask[idx]
    const o = idx * 4
    if (alpha <= 0.001) {
      rgba[o] = rgba[o + 1] = rgba[o + 2] = rgba[o + 3] = 0
    } else {
      rgba[o] = Math.round(clamp01(c[0] / 255) * 255)
      rgba[o + 1] = Math.round(clamp01(c[1] / 255) * 255)
      rgba[o + 2] = Math.round(clamp01(c[2] / 255) * 255)
      rgba[o + 3] = Math.round(clamp01(alpha) * 255)
    }
  }
}

writePng(outPath, rgba, SIZE)
