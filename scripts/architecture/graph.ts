/**
 * @file Module graph + cycle detection (T014).
 *
 * Iterative Tarjan SCC over resolved ImportEdges (no recursion depth risk),
 * deterministic shortest-path cycle reporting, scope classification:
 *   cross-layer / cross-package -> fatal (DEP-DENY-08, ARCH-CYCLE-CROSS-BOUNDARY)
 *   intra-layer                 -> advisory (ARCH-CYCLE-INTRA-LAYER)
 * per layers.json cyclePolicy.
 */

import type { LoadedConfig } from './config.ts'
import { layerForFile, packageForFile } from './config.ts'
import type { ImportEdge } from './resolve.ts'
import { makeViolation, type ArchitectureViolation } from './report.ts'

export interface CycleReport {
  scope: 'cross-layer' | 'cross-package' | 'intra-layer'
  severity: 'fatal' | 'advisory'
  path: string[]
  ruleId: 'ARCH-CYCLE-CROSS-BOUNDARY' | 'ARCH-CYCLE-INTRA-LAYER'
}

interface Graph {
  nodes: string[]
  adj: Map<string, string[]>
}

function buildGraph(edges: ImportEdge[]): Graph {
  const adj = new Map<string, Set<string>>()
  const nodes = new Set<string>()
  for (const e of edges) {
    nodes.add(e.fromFile)
    if (e.resolution === 'resolved' && e.toTarget.variant === 'layer' && e.toTarget.file) {
      nodes.add(e.toTarget.file)
      const set = adj.get(e.fromFile) ?? new Set<string>()
      set.add(e.toTarget.file)
      adj.set(e.fromFile, set)
    }
  }
  const sortedAdj = new Map<string, string[]>()
  for (const node of [...nodes].sort()) {
    sortedAdj.set(node, [...(adj.get(node) ?? new Set<string>())].sort())
  }
  return { nodes: [...nodes].sort(), adj: sortedAdj }
}

/** Iterative Tarjan: returns SCCs (arrays of node ids), deterministic order. */
export function tarjanScc(nodes: string[], adj: Map<string, string[]>): string[][] {
  let index = 0
  const indices = new Map<string, number>()
  const lowlink = new Map<string, number>()
  const onStack = new Set<string>()
  const stack: string[] = []
  const sccs: string[][] = []

  for (const start of nodes) {
    if (indices.has(start)) continue
    // frame: node, neighbour index
    const frames: { node: string; next: number }[] = [{ node: start, next: 0 }]
    indices.set(start, index)
    lowlink.set(start, index)
    index += 1
    stack.push(start)
    onStack.add(start)

    while (frames.length > 0) {
      const frame = frames[frames.length - 1]
      if (frame === undefined) throw new Error('Tarjan invariant: missing active frame')
      const neighbours = adj.get(frame.node) ?? []
      if (frame.next < neighbours.length) {
        const neighbour = neighbours[frame.next]
        if (neighbour === undefined) throw new Error('Tarjan invariant: missing neighbour')
        frame.next += 1
        if (!indices.has(neighbour)) {
          indices.set(neighbour, index)
          lowlink.set(neighbour, index)
          index += 1
          stack.push(neighbour)
          onStack.add(neighbour)
          frames.push({ node: neighbour, next: 0 })
        } else if (onStack.has(neighbour)) {
          lowlink.set(frame.node, Math.min(lowlink.get(frame.node) ?? 0, indices.get(neighbour) ?? 0))
        }
      } else {
        frames.pop()
        if (frames.length > 0) {
          const parent = frames[frames.length - 1]
          if (parent === undefined) throw new Error('Tarjan invariant: missing parent frame')
          lowlink.set(parent.node, Math.min(lowlink.get(parent.node) ?? 0, lowlink.get(frame.node) ?? 0))
        }
        if ((lowlink.get(frame.node) ?? 0) === (indices.get(frame.node) ?? 0)) {
          const scc: string[] = []
          while (true) {
            const popped = stack.pop()
            if (popped === undefined) break
            onStack.delete(popped)
            scc.push(popped)
            if (popped === frame.node) break
          }
          sccs.push(scc.sort())
        }
      }
    }
  }
  return sccs
}

/** Deterministic shortest cycle through `start` inside the SCC, via BFS. */
function shortestCycle(start: string, members: Set<string>, adj: Map<string, string[]>): string[] {
  const prev = new Map<string, string>()
  const queue: string[] = [start]
  const seen = new Set<string>([start])
  while (queue.length > 0) {
    const node = queue.shift() as string
    for (const neighbour of adj.get(node) ?? []) {
      if (!members.has(neighbour)) continue
      if (neighbour === start) {
        return [...reconstruct(start, node, prev), start]
      }
      if (!seen.has(neighbour)) {
        seen.add(neighbour)
        prev.set(neighbour, node)
        queue.push(neighbour)
      }
    }
  }
  return [start, start]
}

/** Path from `start` to `end` following prev pointers (prev.get(end) -> ... -> start). */
function reconstruct(start: string, end: string, prev: Map<string, string>): string[] {
  const back: string[] = [end]
  let cur = end
  while (cur !== start) {
    const parent = prev.get(cur)
    if (parent === undefined) break
    cur = parent
    back.push(cur)
  }
  back.reverse()
  return back
}

export function detectCycles(config: LoadedConfig, edges: ImportEdge[]): { cycles: CycleReport[]; violations: ArchitectureViolation[] } {
  const graph = buildGraph(edges)
  const sccs = tarjanScc(graph.nodes, graph.adj)
  const cycles: CycleReport[] = []
  const violations: ArchitectureViolation[] = []
  const fatal = new Set(config.layers.cyclePolicy.fatalScopes)
  const advisory = new Set(config.layers.cyclePolicy.advisoryScopes)

  for (const scc of sccs) {
    const start = scc[0]
    if (start === undefined) throw new Error('Tarjan invariant: empty component')
    const members = new Set(scc)
    const selfLoop = scc.length === 1 && (graph.adj.get(start) ?? []).includes(start)
    if (scc.length < 2 && !selfLoop) continue
    const path = shortestCycle(start, members, graph.adj)
    const layers = new Set(scc.map((f) => layerForFile(config, f) ?? 'unknown'))
    const packages = new Set(scc.map((f) => packageForFile(config, f) ?? 'unknown'))
    const scope: CycleReport['scope'] = layers.size > 1 ? 'cross-layer' : packages.size > 1 ? 'cross-package' : 'intra-layer'
    const severity: CycleReport['severity'] = fatal.has(scope) ? 'fatal' : advisory.has(scope) ? 'advisory' : 'fatal'
    const ruleId = severity === 'fatal' ? 'ARCH-CYCLE-CROSS-BOUNDARY' : 'ARCH-CYCLE-INTRA-LAYER'
    cycles.push({ scope, severity, path, ruleId })
    violations.push(
      makeViolation({
        ruleId,
        severity,
        file: path[0] ?? null,
        line: null,
        message: `${scope} cycle detected: ${path.join(' -> ')}`,
        remediation: severity === 'fatal' ? 'Break the cycle by moving shared code to a lower layer or extracting a module.' : 'Review the intra-layer cycle; it is advisory but should be simplified.',
      }),
    )
  }
  return { cycles, violations }
}
