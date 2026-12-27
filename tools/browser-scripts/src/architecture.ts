interface Collection {
  addClass(name: string): Collection
  removeClass(name: string): Collection
  edges(): Collection
}

interface Graph {
  elements(): Collection
  on(event: "tap", selector: "node", callback: (event: {
    target: { closedNeighborhood(): Collection }
  }) => void): void
  on(event: "tap", callback: (event: { target: unknown }) => void): void
}

declare function cytoscape(options: {
  container: HTMLElement
  elements: { nodes: unknown[], edges: unknown[] }
  layout: {
    name: string
    animate: boolean
    nodeRepulsion(): number
    idealEdgeLength(): number
  }
  style: { selector: string, style: Record<string, string | number> }[]
}): Graph

const ink = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(`--${name}`).trim();
const painted = (kind: string, shape: string, color: string) => ({ selector: `node[type = "${kind}"]`, style: { shape, 'background-color': ink(color) } });
const map = cytoscape({
  container: document.getElementById('map')!,
  elements: JSON.parse(document.getElementById("elements")!.textContent!),
  layout: { name: 'cose', animate: false, nodeRepulsion: () => 40000, idealEdgeLength: () => 80 },
  style: [
    { selector: 'node', style: { label: 'data(label)', color: ink('text'), 'font-size': 9, 'text-wrap': 'wrap', 'text-valign': 'bottom', 'text-margin-y': 3, width: 14, height: 14 } },
    painted('crate', 'ellipse', 'pink'),
    painted('unit', 'round-rectangle', 'sky'),
    painted('internal', 'round-rectangle', 'lilac'),
    painted('binary', 'rectangle', 'butter'),
    painted('program', 'hexagon', 'mint'),
    painted('event-group', 'tag', 'peach'),
    painted('compositor', 'barrel', 'mauve'),
    painted('socket', 'diamond', 'mauve'),
    { selector: 'edge', style: { width: 1, 'line-color': ink('edge'), 'target-arrow-color': ink('edge'), 'target-arrow-shape': 'triangle', 'curve-style': 'bezier', 'arrow-scale': 0.6 } },
    { selector: 'edge[type = "ordering"]', style: { 'line-style': 'dashed' } },
    { selector: '.faded', style: { opacity: 0.12 } },
    { selector: 'edge.lit', style: { label: 'data(label)', color: ink('soft'), 'font-size': 8, 'text-rotation': 'autorotate' } },
  ],
});
map.on('tap', 'node', (tapped) => {
  const near = tapped.target.closedNeighborhood();
  map.elements().addClass('faded').removeClass('lit');
  near.removeClass('faded');
  near.edges().addClass('lit');
});
map.on('tap', (tapped) => {
  if (tapped.target === map) map.elements().removeClass('faded').removeClass('lit');
});
