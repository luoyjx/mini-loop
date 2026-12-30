// Run with node --test docs/proactive/design.test.mjs. No browser or SDK required.
import { strict as assert } from 'node:assert'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'

const source = path => readFileSync(new URL(path, import.meta.url), 'utf8')
const guide = source('design.html')
const palette = JSON.parse(guide.match(/<script id="palette" type="application\/json">([\s\S]+?)<\/script>/)[1])
const css = source('phone.css')
const swift = source('../../apple/Apps/Shared/Components.swift')
const roots = Array.from(css.matchAll(/:root\s*\{([^}]+)\}/g), m => m[1])
const colors = Object.fromEntries(palette.map(([name, , light, dark]) => [name, [light, dark]]))

test('Every native color pair has the same light and dark values on the phone and in the guide', () => {
  const pairs = [...swift.matchAll(/static let (\w+) = adaptive\(0x(\w+), 0x(\w+)\)/g)]
  assert.equal(new Set(palette.map(([, key]) => key)).size, palette.length)
  assert.equal(pairs.length, palette.length)
  for (const [, token, light, dark] of pairs) assert.deepEqual(colors[token], [light, dark], token)
  for (const [name, key] of palette) {
    const values = roots.slice(0, 2).map(root => root.match(new RegExp(key + ':\\s*#([0-9a-f]{6});', 'i'))?.[1].toUpperCase())
    assert.deepEqual(values, colors[name], key)
  }
  for (const hex of colors.paper) assert.ok(source('phone.html').toUpperCase().includes('CONTENT="#' + hex + '"'))
})

test('The four corner sizes match between platforms', () => {
  for (const name of ['control', 'row', 'card', 'composer']) {
    const size = swift.match(new RegExp('static let ' + name + ': CGFloat = (\\d+)'))[1]
    assert.ok(roots[0].includes('--' + name + ':' + size + 'px;'), name)
  }
})

function luminance(hex) {
  const [r, g, b] = hex.match(/../g).map(channel => {
    const v = parseInt(channel, 16) / 255
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

function checkContrast(foreground, background, label) {
  const [a, b] = [foreground, background].map(luminance).sort((x, y) => x - y)
  const ratio = (b + 0.05) / (a + 0.05)
  assert.ok(ratio >= 4.5, label + ' has text contrast ' + ratio.toFixed(2))
  return ratio
}

test('Body, status, action and highlighted text have at least 4.5 to 1 contrast in both modes', t => {
  const roles = {
    ink: ['paper', 'rail', 'raised', 'selection', 'surface'],
    muted: ['paper', 'rail', 'raised', 'selection', 'surface'],
    brand: ['paper', 'rail', 'raised', 'selection', 'surface'],
    success: ['paper', 'surface'], danger: ['paper', 'raised'], caution: ['rail', 'paper'],
    matchInk: ['match'], outgoingInk: ['outgoing'], onAction: ['action']
  }
  const ratios = []
  for (const [fg, backgrounds] of Object.entries(roles)) {
    for (const bg of backgrounds) {
      for (const mode of [0, 1]) ratios.push(checkContrast(colors[fg][mode], colors[bg][mode], fg + '/' + bg))
    }
  }
  t.diagnostic(ratios.length + ' combinations, minimum ' + Math.min(...ratios).toFixed(2))
})

test('Additional bot monograms use the same high-contrast pairs across both clients', () => {
  const pairs = [...swift.matchAll(/\(adaptive\(0x(\w+), 0x(\w+)\), adaptive\(0x(\w+), 0x(\w+)\)\)/g)]
  assert.equal(pairs.length, 3)
  pairs.forEach(([, fg, darkFg, bg, darkBg], index) => {
    const selector = '[data-tone="' + (index + 1) + '"]'
    const styles = css.split(selector).slice(1).map(text => text.split('}')[0].match(/#[\da-f]{6}/gi).map(hex => hex.slice(1).toUpperCase()))
    assert.deepEqual(styles, [[fg, bg], [darkFg, darkBg]], selector)
    for (const [ink, tile] of styles) checkContrast(ink, tile, selector)
  })
})
