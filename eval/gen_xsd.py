#!/usr/bin/env python3
"Generate compact static Rust XSD grammar (`specs/xsd_grammar.rs`) from official CII & UBL XSDs."
from pathlib import Path
import xml.etree.ElementTree as ET

XS_NS = 'http://www.w3.org/2001/XMLSchema'
XS = f'{{{XS_NS}}}'
BASE_MAP = dict(decimal='Decimal', integer='Decimal', nonNegativeInteger='Decimal', positiveInteger='Decimal',
    date='Date', time='Time', dateTime='DateTime', boolean='Boolean', base64Binary='Base64')
FX_DIR = 'eval/oracle/zf-config/Schema/factur-x-1.09.2'
XR_DIR = 'eval/oracle/xr-config/resources'
_FX_PROFS = [('MIN', 0, 'MINIMUM'), ('BWL', 1, 'BASICWL'), ('BAS', 2, 'BASIC'), ('EN', 3, 'EN16931'), ('EXT', 4, 'EXTENDED')]
_FX_SCHEMAS = [(f'ROOT_FX_{k}', f'{FX_DIR}/{i}_Factur-X_1.09.2_{p}/Factur-X_1.09.2_{p}.xsd', 'CrossIndustryInvoice') for k, i, p in _FX_PROFS]
_UBL_SCHEMAS = [('ROOT_UBL_INV', f'{XR_DIR}/ubl/2.1/xsd/maindoc/UBL-Invoice-2.1.xsd', 'Invoice'),
    ('ROOT_UBL_CN', f'{XR_DIR}/ubl/2.1/xsd/maindoc/UBL-CreditNote-2.1.xsd', 'CreditNote')]
SCHEMAS = [('ROOT_CII_D16B', f'{XR_DIR}/cii/16b/xsd/CrossIndustryInvoice_100pD16B.xsd', 'CrossIndustryInvoice'), *_FX_SCHEMAS, *_UBL_SCHEMAS]

def _qname(ref: str, nm: dict, tns: str) -> tuple[str, str]:
    if ':' in ref:
        pre, loc = ref.split(':', 1)
        return (nm.get(pre, ''), loc)
    return (nm.get('', tns), ref)

def _occurs(el) -> tuple[int, int]:
    mn = int(el.attrib.get('minOccurs', '1'))
    mx_s = el.attrib.get('maxOccurs', '1')
    mx = 65535 if mx_s == 'unbounded' else int(mx_s)
    return (min(mn, 255), min(mx, 65535))

def _load_bundle(entry: Path):
    docs, ns_maps = {}, {}
    def walk(p: Path):
        p = p.resolve()
        if p in docs: return
        root = ET.parse(p).getroot()
        docs[p] = (root.attrib.get('targetNamespace', ''), root)
        ns_maps[p] = {pre: uri for _, (pre, uri) in ET.iterparse(p, events=('start-ns',))}
        for tag in ('import', 'include'):
            for el in root.findall(f'{XS}{tag}'):
                loc = el.attrib.get('schemaLocation')
                if not loc: continue
                t = (p.parent / loc).resolve()
                if t.exists(): walk(t)
    walk(entry)
    g_elems, c_types, s_types = {}, {}, {}
    for p, (tns, root) in docs.items():
        nm = ns_maps[p]
        for ch in root:
            t, name = ch.tag.replace(XS, ''), ch.attrib.get('name')
            if not name: continue
            if t == 'element': g_elems[(tns, name)] = (ch, nm, tns, p)
            elif t == 'complexType': c_types[(tns, name)] = (ch, nm, tns, p)
            elif t == 'simpleType': s_types[(tns, name)] = (ch, nm, tns, p)
    return g_elems, c_types, s_types

class GrammarBuilder:
    def __init__(self):
        self.ns_list, self.ns_idx = [], {}
        self.types, self.type_dedup, self.file_type_memo = [], {}, {}
        self.children, self.children_dedup = [], {}
        self.attrs, self.attrs_dedup = [], {}

    def intern_ns(self, uri: str) -> int:
        if uri not in self.ns_idx:
            self.ns_idx[uri] = len(self.ns_list)
            self.ns_list.append(uri)
        return self.ns_idx[uri]

    def _intern_slice(self, pool: list, dedup: dict, items: tuple) -> tuple[int, int]:
        if not items: return (0, 0)
        if items not in dedup:
            dedup[items] = (len(pool), len(items))
            pool.extend(items)
        return dedup[items]

    def intern_type(self, kind: str, children: tuple, attrs: tuple) -> int:
        key = (kind, self._intern_slice(self.children, self.children_dedup, children), self._intern_slice(self.attrs, self.attrs_dedup, attrs))
        if key not in self.type_dedup:
            self.type_dedup[key] = len(self.types)
            self.types.append(key)
        return self.type_dedup[key]

    def compile_root(self, entry: Path, root_name: str) -> tuple[int, str, int]:
        g_elems, c_types, s_types = _load_bundle(entry)
        local_memo = {}

        def resolve_base(ty) -> str:
            if ty[0] == XS_NS: return BASE_MAP.get(ty[1], 'Any')
            if ty in s_types:
                el, nm, tns, _ = s_types[ty]
                r = el.find(f'{XS}restriction')
                if r is not None and 'base' in r.attrib: return resolve_base(_qname(r.attrib['base'], nm, tns))
            if ty in c_types:
                el, nm, tns, _ = c_types[ty]
                sc = el.find(f'{XS}simpleContent')
                if sc is not None:
                    for sub in sc:
                        if 'base' in sub.attrib: return resolve_base(_qname(sub.attrib['base'], nm, tns))
            return 'Any'

        def apply_attr(res: dict, a):
            an = a.attrib.get('name')
            if not an: return
            use = a.attrib.get('use', 'optional')
            if use == 'prohibited': res.pop(an, None)
            else: res[an] = (use == 'required')

        def collect_attrs(el, nm, tns) -> dict:
            res = {}
            for wtag in (f'{XS}simpleContent', f'{XS}complexContent'):
                w = el.find(wtag)
                if w is None: continue
                for sub in w:
                    if 'base' in sub.attrib:
                        bty = _qname(sub.attrib['base'], nm, tns)
                        if bty in c_types:
                            bel, bnm, btns, _ = c_types[bty]
                            res.update(collect_attrs(bel, bnm, btns))
                    for a in sub.findall(f'{XS}attribute'): apply_attr(res, a)
            for a in el.findall(f'{XS}attribute'): apply_attr(res, a)
            return res

        def compile_children(container, nm, tns) -> tuple:
            out = []
            for sub in container.findall(f'{XS}element'):
                mn, mx = _occurs(sub)
                if 'ref' in sub.attrib:
                    rk = _qname(sub.attrib['ref'], nm, tns)
                    ge, gnm, gtns, _ = g_elems[rk]
                    c_ns, c_name, c_ty = rk[0], rk[1], compile_named(_qname(ge.attrib['type'], gnm, gtns))
                else:
                    c_ns, c_name = tns, sub.attrib['name']
                    if 'type' in sub.attrib: c_ty = compile_named(_qname(sub.attrib['type'], nm, tns))
                    else:
                        inline = sub.find(f'{XS}complexType')
                        c_ty = compile_inline(inline, nm, tns) if inline is not None else self.intern_type('Leaf(BaseKind::Any)', (), ())
                out.append((self.intern_ns(c_ns), c_name, c_ty, mn, mx))
            return tuple(out)

        def compile_inline(el, nm, tns) -> int:
            attrs = tuple(sorted(collect_attrs(el, nm, tns).items()))
            if el.find(f'{XS}simpleContent') is not None:
                sc = el.find(f'{XS}simpleContent')
                base = next((resolve_base(_qname(sub.attrib['base'], nm, tns)) for sub in sc if 'base' in sub.attrib), 'Any')
                return self.intern_type(f'Leaf(BaseKind::{base})', (), attrs)
            seq, ch = el.find(f'{XS}sequence'), el.find(f'{XS}choice')
            if seq is not None and seq.find(f'{XS}any') is not None: return self.intern_type('AnyXml', (), attrs)
            container = seq if seq is not None else ch
            kind = 'Choice' if ch is not None and seq is None else 'Sequence'
            kids = compile_children(container, nm, tns) if container is not None else ()
            return self.intern_type(kind, kids, attrs)

        def compile_named(ty) -> int:
            if ty in local_memo: return local_memo[ty]
            if ty[0] == XS_NS or ty in s_types:
                idx = self.intern_type(f'Leaf(BaseKind::{resolve_base(ty)})', (), ())
                local_memo[ty] = idx
                return idx
            el, nm, tns, src_path = c_types[ty]
            fkey = (src_path, ty)
            if fkey in self.file_type_memo:
                local_memo[ty] = self.file_type_memo[fkey]
                return local_memo[ty]
            if el.find(f'{XS}simpleContent') is not None:
                idx = compile_inline(el, nm, tns)
                local_memo[ty] = self.file_type_memo[fkey] = idx
                return idx
            slot = len(self.types)
            local_memo[ty] = self.file_type_memo[fkey] = slot
            self.types.append(None)
            attrs = tuple(sorted(collect_attrs(el, nm, tns).items()))
            seq, ch = el.find(f'{XS}sequence'), el.find(f'{XS}choice')
            if seq is not None and seq.find(f'{XS}any') is not None:
                key = ('AnyXml', (0, 0), self._intern_slice(self.attrs, self.attrs_dedup, attrs))
            else:
                container = seq if seq is not None else ch
                kind = 'Choice' if ch is not None and seq is None else 'Sequence'
                kids = compile_children(container, nm, tns) if container is not None else ()
                key = (kind, self._intern_slice(self.children, self.children_dedup, kids), self._intern_slice(self.attrs, self.attrs_dedup, attrs))
            self.types[slot] = key
            return slot

        root_k = next(k for k in g_elems if k[1] == root_name)
        r_el, r_nm, r_tns, _ = g_elems[root_k]
        return (self.intern_ns(root_k[0]), root_k[1], compile_named(_qname(r_el.attrib['type'], r_nm, r_tns)))

def render_rust(gb: GrammarBuilder, roots: list) -> str:
    lines = ['// @generated by eval/gen_xsd.py from official CII D16B, Factur-X 1.09.2 & UBL 2.1 XSDs.', '']
    lines.append('const NS_TABLE: &[&str] = &[')
    for u in gb.ns_list: lines.append(f'    "{u}",')
    lines.append('];\n\nconst ATTRS: &[(&str, bool)] = &[')
    for name, req in gb.attrs: lines.append(f'    ("{name}", {"true" if req else "false"}),')
    lines.append('];\n\nconst CHILDREN: &[(u16, &str, u16, u8, u16)] = &[')
    for ns, name, ty, mn, mx in gb.children: lines.append(f'    ({ns}, "{name}", {ty}, {mn}, {mx}),')
    lines.append('];\n\nconst TYPES: &[(ContentKind, u16, u16, u16, u16)] = &[')
    for kind, (co, cl), (ao, al) in gb.types: lines.append(f'    (ContentKind::{kind}, {co}, {cl}, {ao}, {al}),')
    lines.append('];\n')
    for rname, (ns, name, ty) in roots: lines.append(f'const {rname}: (u16, &str, u16) = ({ns}, "{name}", {ty});')
    lines.append('')
    return '\n'.join(lines)

def main():
    gb = GrammarBuilder()
    roots = [(name, gb.compile_root(Path(p), rn)) for name, p, rn in SCHEMAS]
    out = Path('specs/xsd_grammar.rs')
    out.write_text(render_rust(gb, roots))
    print(f'Wrote {out}: {len(gb.ns_list)} ns, {len(gb.types)} types, {len(gb.children)} children, {len(gb.attrs)} attrs ({out.stat().st_size} bytes)')

if __name__ == '__main__': main()
