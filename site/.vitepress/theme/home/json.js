const mark = text => ({ kind: 'mark', text })
const key = name => [{ kind: 'key', text: JSON.stringify(name) }, mark(': ')]
const size = list => list.reduce((total, token) => total + token.text.length, 0)

function flat(value) {
  if (value === null || typeof value !== 'object') return [{ kind: typeof value === 'string' ? 'string' : 'literal', text: JSON.stringify(value) }]
  const array = Array.isArray(value)
  const items = array ? value.map(flat) : Object.entries(value).map(([name, item]) => [...key(name), ...flat(item)])
  if (!items.length) return [mark(array ? '[]' : '{}')]
  const out = [mark(array ? '[' : '{ ')]
  items.forEach((item, index) => {
    if (index) out.push(mark(', '))
    out.push(...item)
  })
  out.push(mark(array ? ']' : ' }'))
  return out
}

export function pretty(value, limit = 54) {
  const rows = []
  const walk = (prefix, item, depth, comma) => {
    const indent = mark('  '.repeat(depth))
    const inline = flat(item)
    if (item === null || typeof item !== 'object' || (depth > 0 && depth * 2 + size(prefix) + size(inline) <= limit)) {
      rows.push([indent, ...prefix, ...inline, ...(comma ? [mark(',')] : [])])
      return
    }
    const array = Array.isArray(item)
    rows.push([indent, ...prefix, mark(array ? '[' : '{')])
    const items = array ? item.map(child => [[], child]) : Object.entries(item).map(([name, child]) => [key(name), child])
    items.forEach(([lead, child], index) => walk(lead, child, depth + 1, index < items.length - 1))
    rows.push([indent, mark((array ? ']' : '}') + (comma ? ',' : ''))])
  }
  walk([], value, 0, false)
  return rows
}
