-- SPIKE: the same value-noise fbm and centroid as the wasm guest and YS.
local M = {}

local function hash(ix, iy)
  local h = (ix * 1619 + iy * 31337) & 0x3ff
  h = (h * (h * h * 60493 + 19990303) + 1376312589) & 0x7fffffff
  return h / 2147483647.0
end

local function value(x, y)
  local ix, iy = math.floor(x), math.floor(y)
  local fx, fy = x - ix, y - iy
  local sx, sy = fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy)
  local a, b = hash(ix, iy), hash(ix + 1, iy)
  local c, d = hash(ix, iy + 1), hash(ix + 1, iy + 1)
  local top = a + (b - a) * sx
  local bot = c + (d - c) * sx
  return top + (bot - top) * sy
end

function M.fbm(x, y, octaves)
  local sum, amp, freq = 0.0, 0.5, 1.0
  for _ = 1, octaves do
    sum = sum + amp * value(x * freq, y * freq)
    amp = amp * 0.5
    freq = freq * 2.0
  end
  return sum
end

function M.centroid(points)
  local sx, sy, n = 0.0, 0.0, 0
  for _, p in ipairs(points) do
    sx = sx + p.x
    sy = sy + p.y
    n = n + 1
  end
  local d = math.max(n, 1)
  return { x = sx / d, y = sy / d, n = n }
end

-- For the tests: an endless loop, a memory hog, a global write, a table out.
function M.spin() while true do end end
function M.hog() local t = {} local i = 1 while true do t[i] = {i, i, i, i} i = i + 1 end end
function M.leak(x) counter = x return x end
function M.keys(n) local t = {} for i = 1, n do t["k" .. i] = i end return t end
function M.sin(x) return math.sin(x) end

return M
