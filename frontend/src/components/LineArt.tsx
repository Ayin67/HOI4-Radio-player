// AERO · 轨道线稿手册 (Original Orbital Line-Art System, Round 5)
// Four original drawings on one 320×200 grid, one 1.8px technical pen, one print palette.
// Every mark is authored here as plain vector geometry; no third-party artwork, fonts or
// official insignia are traced or embedded. Each motif is bound to a real product moment:
//   Sputnik         → Now Playing / signal transmission and loading
//   Voyager         → Radio archive / Golden Record library roam
//   Dongfanghong-1  → Orbital Radio tuner / broadcast music
//   Cassini         → Cassini wind-down / sleep timer and weekly almanac
import type { ReactNode } from 'react';

const INK = '#211F1C';
const CREAM = '#F7F2E7';

function Frame({ kind, title, className = '', children }: { kind: string; title?: string; className?: string; children: ReactNode }) {
  return (
    <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 200" className={`la-art la-${kind} ${className}`} role={title ? 'img' : undefined} aria-label={title} aria-hidden={title ? undefined : true} fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" focusable="false">
      {title ? <title>{title}</title> : null}{children}
    </svg>
  );
}

/** 斯普特尼克 · PS-1 sphere, pressure seams and four swept-back whip antennas. */
export function SputnikArt({ title = '斯普特尼克号原创线稿', className = '' }: { title?: string; className?: string }) {
  return (
    <Frame kind="sputnik" title={title} className={className}>
      {/* hard colour plate + registration marks */}
      <rect x="20" y="156" width="38" height="8" fill="var(--la-accent, var(--print-red))" stroke="none" />
      <rect x="20" y="168" width="18" height="4" fill="var(--la-gold, var(--print-oldgold))" stroke="none" />
      <path d="M290 32h12M296 26v12M28 44h8M32 40v8" strokeWidth="1.6" />
      {/* polar orbit trace */}
      <ellipse cx="168" cy="78" rx="96" ry="30" stroke="var(--la-gold, var(--print-oldgold))" strokeWidth="1.4" strokeDasharray="2 7" transform="rotate(-18 168 78)" />
      {/* four swept-back antennas drawn first so the sphere covers their roots */}
      <g strokeWidth="2.1">
        <path d="M146 102 C 130 124, 104 143, 62 155" />
        <path d="M156 118 C 141 141, 121 163, 94 190" />
        <path d="M182 120 C 188 145, 197 170, 220 191" />
        <path d="M196 104 C 214 126, 248 144, 291 156" />
      </g>
      <g fill="currentColor" stroke="none"><circle cx="62" cy="155" r="2.6" /><circle cx="94" cy="190" r="2.6" /><circle cx="220" cy="191" r="2.6" /><circle cx="291" cy="156" r="2.6" /></g>
      <g strokeWidth="1.5"><path d="M150 109l5-6M164 125l2-8M186 127l-3-7M195 110l-4 6" /></g>
      {/* sphere: solid oxidised-red print block with technical seams */}
      <circle cx="170" cy="78" r="37" fill="var(--la-accent, var(--print-red))" stroke="none" />
      <circle cx="170" cy="78" r="37" stroke="currentColor" strokeWidth="2.4" />
      <g stroke="var(--la-seam, #F7F2E7)" strokeWidth="1.6">
        <ellipse cx="170" cy="78" rx="37" ry="13.5" />
        <path d="M170 41 C 198 58, 198 98, 170 115" />
        <path d="M170 41 C 142 58, 142 98, 170 115" />
        <path d="M137 95 Q170 112 203 95" />
      </g>
      <g fill="var(--la-seam, #F7F2E7)" stroke="none"><circle cx="144" cy="51" r="1.5" /><circle cx="197" cy="56" r="1.5" /><circle cx="191" cy="108" r="1.5" /><circle cx="149" cy="103" r="1.5" /></g>
      {/* transmitted signal arcs */}
      <g stroke="var(--la-gold, var(--print-oldgold))" strokeWidth="1.9">
        <path d="M220 44 A 34 34 0 0 1 239 75" />
        <path d="M235 29 A 54 54 0 0 1 264 76" />
        <path d="M250 15 A 74 74 0 0 1 289 77" />
      </g>
      <path d="M25 187h26M270 187h26" strokeWidth="1.2" stroke="currentColor" opacity=".55" />
      <text x="306" y="191" textAnchor="end" fill="currentColor" stroke="none" fontFamily="'IBM Plex Mono', monospace" fontSize="7" letterSpacing="1.4">PS-1 / 1957</text>
    </Frame>
  );
}

/** 旅行者号 · high-gain dish, decagonal bus, Golden Record, lattice booms and RTG. */
export function VoyagerArt({ title = '旅行者号原创线稿', className = '' }: { title?: string; className?: string }) {
  return (
    <Frame kind="voyager" title={title} className={className}>
      {/* print blocks + star flecks */}
      <rect x="18" y="24" width="10" height="44" fill="var(--la-accent, var(--print-red))" stroke="none" />
      <rect x="33" y="24" width="4" height="20" fill="var(--la-gold, var(--print-oldgold))" stroke="none" />
      <rect x="292" y="146" width="10" height="30" fill="var(--la-gold, var(--print-oldgold))" stroke="none" />
      <g fill="currentColor" stroke="none"><circle cx="266" cy="34" r="1.6" /><circle cx="292" cy="58" r="1.2" /><circle cx="48" cy="138" r="1.3" /><circle cx="214" cy="22" r="1.1" /></g>
      <path d="M280 24h10M285 19v10M54 108h8M58 104v8" strokeWidth="1.4" />
      {/* magnetometer lattice boom (left) */}
      <g strokeWidth="1.8">
        <path d="M160 141 L 56 172 M158 147 L 57 181" />
        <path d="M150 144l-4 8 15-12-4 8 15-12-4 8 15-12-4 8 15-12-4 8 15-12-4 8 15-12-4 8" strokeWidth="1.2" />
      </g>
      <rect x="38" y="170" width="18" height="13" fill="none" stroke="currentColor" strokeWidth="1.8" transform="rotate(-16 47 176)" />
      <path d="M39 176l-11 4" stroke="var(--la-gold, var(--print-oldgold))" strokeWidth="2.2" />
      {/* RTG boom + three radioisotope units (right-down) */}
      <g strokeWidth="1.8"><path d="M208 146 L 282 174 M206 152 L 280 181" /><path d="M222 152l3 9 9-7 3 9 9-8 3 9 9-8 3 9 9-8" strokeWidth="1.1" /></g>
      <g fill="var(--la-gold, var(--print-oldgold))" stroke={INK} strokeWidth="1.6">
        <rect x="238" y="156" width="13" height="12" rx="2" transform="rotate(21 244 162)" />
        <rect x="256" y="163" width="13" height="12" rx="2" transform="rotate(21 262 169)" />
        <rect x="274" y="170" width="13" height="12" rx="2" transform="rotate(21 280 176)" />
      </g>
      {/* high-gain parabolic antenna */}
      <g transform="rotate(-22 122 78)">
        <ellipse cx="122" cy="78" rx="62" ry="42" stroke="currentColor" strokeWidth="2.4" />
        <ellipse cx="122" cy="80" rx="50" ry="33" stroke="currentColor" strokeWidth="1.5" />
        <path d="M122 36 C 96 58, 96 98, 122 120 M122 36 C 148 58, 148 98, 122 120" stroke="var(--la-gold, var(--print-oldgold))" strokeWidth="1.5" />
        <path d="M72 93 Q122 110 172 81" stroke="currentColor" strokeWidth="1.3" />
        {/* feed tripod + horn */}
        <path d="M78 50 L 122 81 M164 48 L 122 81 M121 119 L 122 81" stroke="currentColor" strokeWidth="1.7" />
        <circle cx="122" cy="81" r="7.5" fill="var(--la-gold, var(--print-oldgold))" stroke={INK} strokeWidth="1.7" />
        <circle cx="122" cy="81" r="2.4" fill={INK} stroke="none" />
      </g>
      {/* bus: decagon, star trackers, thruster and instrument accents */}
      <polygon points="188,99 207,105 217,121 217,141 202,156 180,158 162,148 154,130 160,110 172,101" fill="none" stroke="currentColor" strokeWidth="2.4" />
      <path d="M174 104l-7 22M204 108l9 13M166 137l38 17" strokeWidth="1.3" stroke="var(--la-gold, var(--print-oldgold))" />
      <polygon points="206,108 218,96 224,101 216,114" fill="none" stroke="currentColor" strokeWidth="1.8" />
      <circle cx="214" cy="103" r="2.4" fill="currentColor" stroke="none" />
      <g strokeWidth="1.6"><path d="M168 112 M158 124 M170 113h8v6h-8z" /><rect x="199" y="146" width="10" height="7" /></g>
      {/* golden record mounted on bus face */}
      <circle cx="182" cy="131" r="17.5" fill="var(--la-gold, var(--print-oldgold))" stroke={INK} strokeWidth="2" />
      <g stroke={INK} strokeWidth="1.15" fill="none">
        <circle cx="182" cy="131" r="13" /><circle cx="182" cy="131" r="9.5" /><circle cx="182" cy="131" r="6.2" />
        <path d="M182 113.5v5M182 143.5v5M164.5 131h5M194.5 131h5M170 119l3.4 3.4M190.6 139.6l3.4 3.4M194 119l-3.4 3.4M173.4 139.6 170 143" strokeWidth="1" />
      </g>
      <circle cx="182" cy="131" r="2.2" fill={INK} stroke="none" />
      {/* optical scan platform & radio antenna */}
      <path d="M216 117 L 250 102 M243 99l13 6-13 5z" strokeWidth="1.8" />
      <path d="M246 99l8-9 8 11-8 9z" fill={CREAM} stroke={INK} strokeWidth="1.7" />
      <circle cx="252" cy="99" r="1.8" fill={INK} stroke="none" />
      <path d="M160 112 C 142 118, 126 132, 114 148 M153 116 C 134 126, 118 143, 108 160" stroke="currentColor" strokeWidth="1.2" />
      <text x="168" y="193" fill="currentColor" stroke="none" fontFamily="'IBM Plex Mono', monospace" fontSize="7" letterSpacing="1.2">VGR / GOLDEN RECORD</text>
    </Frame>
  );
}

/** 东方红一号 · faceted polyhedron (72-face silhouette), four whips and broadcast melody. */
export function DongfanghongArt({ title = '东方红一号原创线稿', className = '' }: { title?: string; className?: string }) {
  const C: [number, number] = [124, 96];
  const inner: [number, number][] = [[117.4, 64.7], [151.7, 80], [147.8, 117.4], [111, 125.2], [92.2, 92.7]];
  const outer: [number, number][] = [[147.6, 43], [181.7, 102.1], [136.1, 152.7], [73.8, 125], [80.9, 57.2]];
  const pts = (arr: [number, number][]) => arr.map((p) => `${p[0]},${p[1]}`).join(' ');
  return (
    <Frame kind="dongfanghong" title={title} className={className}>
      {/* whips first, peeking out from behind the body */}
      <g strokeWidth="2.1">
        <path d="M72 70 L 22 48" /><path d="M177 68 L 238 38" /><path d="M177 123 L 246 154" /><path d="M74 124 L 20 154" />
      </g>
      <g fill="var(--la-gold, var(--print-oldgold))" stroke={INK} strokeWidth="1.2"><circle cx="22" cy="48" r="3.2" /><circle cx="238" cy="38" r="3.2" /><circle cx="246" cy="154" r="3.2" /><circle cx="20" cy="154" r="3.2" /></g>
      {/* gold editorial block + frequency ticker */}
      <rect x="208" y="166" width="44" height="7" fill="var(--la-accent, var(--print-red))" stroke="none" />
      <path d="M208 177h12M224 177h28" stroke="currentColor" strokeWidth="1.6" />
      <path d="M274 162h9M278.5 157.5v9" strokeWidth="1.4" />
      {/* satellite body: gold print plate, cream + red facets, ink engraved edges */}
      <polygon points={pts(outer)} fill="var(--la-gold, var(--print-oldgold))" stroke={INK} strokeWidth="2" strokeLinejoin="round" />
      <polygon points={`${C[0]},${C[1]} ${pts(inner.slice(0, 2))}`} fill="var(--la-accent, var(--print-red))" stroke="none" />
      <polygon points={`${C[0]},${C[1]} ${pts(inner.slice(2, 4))}`} fill="var(--la-accent, var(--print-red))" stroke="none" />
      <polygon points={`${inner[0][0]},${inner[0][1]} ${inner[4][0]},${inner[4][1]} ${outer[4][0]},${outer[4][1]}`} fill="var(--la-paper, #F3EAD3)" stroke="none" />
      <polygon points={`${inner[1][0]},${inner[1][1]} ${inner[2][0]},${inner[2][1]} ${outer[1][0]},${outer[1][1]}`} fill="var(--la-paper, #F3EAD3)" stroke="none" />
      <polygon points={`${inner[2][0]},${inner[2][1]} ${inner[3][0]},${inner[3][1]} ${outer[2][0]},${outer[2][1]}`} fill={INK} stroke="none" />
      <g stroke={INK} strokeWidth="1.55" strokeLinejoin="round">
        {inner.map((p, i) => <path key={`ci${i}`} d={`M${C[0]} ${C[1]} L ${p[0]} ${p[1]}`} />)}
        <polygon points={pts(inner)} />
        {inner.map((p, i) => { const a = outer[(i + 4) % 5]; const b = outer[i]; return <g key={`face${i}`}><path d={`M${p[0]} ${p[1]} L ${a[0]} ${a[1]} L ${b[0]} ${b[1]} Z`} /></g>; })}
        <polygon points={pts(outer)} />
      </g>
      {/* rivets on selected vertices */}
      <g fill={CREAM} stroke="none">{inner.map((p, i) => <circle key={`dot${i}`} cx={p[0]} cy={p[1]} r="1.7" />)}</g>
      <circle cx={C[0]} cy={C[1]} r="2.4" fill={INK} stroke="none" />
      {/* broadcast melody: arcs and three musical notes */}
      <g stroke="var(--la-gold, var(--print-oldgold))" strokeWidth="1.9">
        <path d="M190 76 A 30 30 0 0 1 201 101" />
        <path d="M202 62 A 48 48 0 0 1 219 102" />
        <path d="M214 48 A 66 66 0 0 1 237 103" />
      </g>
      <g fill="none" strokeWidth="2.1" stroke="var(--la-melody, currentColor)">
        <ellipse cx="223" cy="57" rx="6.6" ry="4.6" transform="rotate(-18 223 57)" fill="var(--la-melody, currentColor)" />
        <path d="M229 55V32l15-4v20" />
        <ellipse cx="236.5" cy="48.5" rx="6.6" ry="4.6" transform="rotate(-18 236.5 48.5)" fill="var(--la-melody, currentColor)" />
        <ellipse cx="270" cy="110" rx="6.6" ry="4.6" transform="rotate(-18 270 110)" fill="var(--la-melody, currentColor)" />
        <path d="M276 108V85" />
        <path d="M276 88q9 1.5 12 8" strokeWidth="2.6" />
      </g>
      <text x="22" y="190" fill="currentColor" stroke="none" fontFamily="'IBM Plex Mono', monospace" fontSize="7" letterSpacing="1.4">DFH-1 / 173 KG / 1970</text>
    </Frame>
  );
}

/** 卡西尼号 · high-gain dish, Huygens saucer, RTG/boom whiskers and ringed Saturn. */
export function CassiniArt({ title = '卡西尼号原创线稿', className = '' }: { title?: string; className?: string }) {
  const zig = Array.from({ length: 14 }, (_, i) => { const x = 192 + i * 7.4; const top = 110 + ((x - 186) * 19) / 118; const bottom = 116 + ((x - 184) * 19) / 120; return `${i === 0 ? 'M' : 'L'}${x.toFixed(1)} ${(i % 2 ? bottom : top).toFixed(1)}`; }).join(' ');
  return (
    <Frame kind="cassini" title={title} className={className}>
      {/* Saturn + rings, upper right backdrop */}
      <g transform="rotate(-18 242 66)">
        <ellipse cx="242" cy="66" rx="62" ry="15" stroke="var(--la-gold, var(--print-oldgold))" strokeWidth="1.8" />
        <ellipse cx="242" cy="66" rx="51" ry="11.2" stroke="var(--la-gold, var(--print-oldgold))" strokeWidth="1.1" />
        <ellipse cx="242" cy="66" rx="41" ry="8" stroke="currentColor" strokeWidth="1" opacity=".65" />
      </g>
      <circle cx="242" cy="64" r="25" fill="var(--la-accent, var(--print-red))" stroke="none" />
      <g transform="rotate(-18 242 66)" stroke="var(--la-gold, var(--print-oldgold))" fill="none">
        <path d="M198 66 A 44 8.5 0 0 0 286 66" strokeWidth="1.6" />
        <path d="M186 66 A 56 12.5 0 0 0 298 66" strokeWidth="1.25" />
        <path d="M174 66 A 68 16.5 0 0 0 310 66" strokeWidth="1.05" />
      </g>
      <g fill="currentColor" stroke="none"><circle cx="36" cy="30" r="1.5" /><circle cx="306" cy="22" r="1.3" /><circle cx="188" cy="22" r="1.1" /><circle cx="298" cy="122" r="1.4" /></g>
      <path d="M26 28h9M30.5 23.5v9" strokeWidth="1.4" />
      {/* RPWS whip antennas sweeping down from bus */}
      <g strokeWidth="1.5">
        <path d="M129 122 C 103 143, 68 161, 24 171" />
        <path d="M138 123 C 117 148, 87 174, 59 191" />
        <path d="M146 123 C 152 147, 166 170, 188 190" />
      </g>
      <g fill="var(--la-gold, var(--print-oldgold))" stroke="none"><circle cx="24" cy="171" r="2.6" /><circle cx="59" cy="191" r="2.6" /><circle cx="188" cy="190" r="2.6" /></g>
      {/* high-gain antenna bowl */}
      <g transform="rotate(-20 104 76)">
        <ellipse cx="104" cy="76" rx="48" ry="35" stroke="currentColor" strokeWidth="2.4" />
        <ellipse cx="104" cy="78" rx="38" ry="27" stroke="currentColor" strokeWidth="1.4" />
        <path d="M104 43 C 86 58, 86 93, 104 109 M104 43 C 122 58, 122 93, 104 109" stroke="var(--la-gold, var(--print-oldgold))" strokeWidth="1.4" />
        <circle cx="104" cy="76" r="5.8" fill="var(--la-gold, var(--print-oldgold))" stroke={INK} strokeWidth="1.6" />
      </g>
      {/* spacecraft bus */}
      <polygon points="132,102 166,96 186,110 184,134 160,146 134,136 124,118" fill="none" stroke="currentColor" strokeWidth="2.4" />
      <g strokeWidth="1.35" stroke="var(--la-gold, var(--print-oldgold))"><path d="M142 104l4 36M165 101l-3 34M128 120l52-12M151 143l32-31" /></g>
      <rect x="164" y="111" width="13" height="9" fill="var(--la-gold, var(--print-oldgold))" stroke={INK} strokeWidth="1.5" />
      {/* Huygens saucer mounted on the sunward side */}
      <g transform="rotate(-24 122 122)">
        <path d="M102 124 Q122 104 142 124" fill="none" stroke="currentColor" strokeWidth="1.9" />
        <ellipse cx="122" cy="125" rx="23" ry="8" fill="var(--la-gold, var(--print-oldgold))" stroke={INK} strokeWidth="1.9" />
        <ellipse cx="122" cy="124" rx="11" ry="2.6" fill="none" stroke={INK} strokeWidth="1.2" />
      </g>
      {/* main engine */}
      <path d="M156 143 L 148 153 L 168 156 L 168 141" fill="none" stroke="currentColor" strokeWidth="2" />
      <path d="M150 154l-10 2M152 156l-8 4" stroke="var(--la-gold, var(--print-oldgold))" strokeWidth="1.3" />
      {/* magnetometer boom: long lattice toward upper right */}
      <g strokeWidth="1.7">
        <path d="M184 116 L 300 135 M186 110 L 300 129" />
        <path d={zig} strokeWidth="1.05" />
      </g>
      <rect x="298" y="126" width="10" height="10" fill="var(--la-gold, var(--print-oldgold))" stroke={INK} strokeWidth="1.4" transform="rotate(10 303 131)" />
      <rect x="18" y="182" width="32" height="5" fill="var(--la-accent, var(--print-red))" stroke="none" />
      <text x="306" y="190" textAnchor="end" fill="currentColor" stroke="none" fontFamily="'IBM Plex Mono', monospace" fontSize="7" letterSpacing="1.2">CASSINI / GRAND FINALE</text>
    </Frame>
  );
}
