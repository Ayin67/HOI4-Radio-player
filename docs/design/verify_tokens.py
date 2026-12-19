#!/usr/bin/env python3
"""Aero Music · tokens.json 对比度校验（stdlib only）。

用法：python docs/design/verify_tokens.py [docs/design/tokens.json]
校验 docs/design/resource-reserve.md §2.4 承诺的 WCAG 2.x 对比度门槛；
改色后必须重跑。退出码 0 = 全部达标，1 = 有不达标项。
"""
import json
import sys
from pathlib import Path


def _lin(c: float) -> float:
    c /= 255.0
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def luminance(hex_color: str) -> float:
    h = hex_color.lstrip('#')
    r, g, b = (_lin(int(h[i:i + 2], 16)) for i in (0, 2, 4))
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def contrast(a: str, b: str) -> float:
    la, lb = luminance(a), luminance(b)
    return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)


def main() -> int:
    path = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).with_name('tokens.json')
    tokens = json.loads(path.read_text(encoding='utf-8'))
    failures: list[str] = []
    worst: dict[str, tuple[float, str]] = {}

    def check(label: str, fg: str, bg: str, need: float) -> None:
        got = contrast(fg, bg)
        if label not in worst or got < worst[label][0]:
            worst[label] = (got, bg)
        if got < need:
            failures.append(f'{label}: {fg} on {bg} = {got:.2f} < {need}')

    for theme in ('light', 'dark'):
        c = tokens['color'][theme]
        planes = c['bg']
        acc = c['accent']
        for plane, bg in planes.items():
            for name in ('primary', 'secondary', 'tertiary'):
                check(f'{theme}/ink.{name}', c['ink'][name], bg, 4.5)
            check(f'{theme}/line.control', c['line']['control'], bg, 3.0)
            for name, value in c['semantic'].items():
                check(f'{theme}/semantic.{name}', value, bg, 4.5)
            check(f'{theme}/accent.text', acc['text'], bg, 4.5)
            check(f'{theme}/accent.base (non-text)', acc['base'], bg, 3.0)
        for plane in ('surface', 'elevated'):
            check(f'{theme}/ink.disabled', c['ink']['disabled'], planes[plane], 3.0)
        for key in ('soft', 'softCanvas'):
            check(f'{theme}/accent.text', acc['text'], acc[key], 4.5)
        check(f'{theme}/accent.on', acc['on'], acc['fill'], 4.5)
        check(f'{theme}/ink.primary', c['ink']['primary'], acc['soft'], 4.5)
        for plate in tokens['plate'][theme]:
            check(f"{theme}/plate.{plate['id']}.line", plate['line'], plate['bg'], 3.0)

    for label, (got, bg) in worst.items():
        print(f'{got:6.2f}  {label:34s} (worst plane {bg})')
    if failures:
        print('\nFAIL:')
        for line in failures:
            print('  ' + line)
        return 1
    print(f'\nOK: {len(worst)} groups checked, all thresholds met.')
    return 0


if __name__ == '__main__':
    sys.exit(main())
