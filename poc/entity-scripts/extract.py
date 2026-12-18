# Reads the props a game's defscript blocks declare, without running the game:
# a .ys file is YAML, and a `props::` block is plain data.
import sys, json, yaml
class L(yaml.SafeLoader): pass
L.add_multi_constructor('!', lambda l, s, n: l.construct_mapping(n, deep=True) if isinstance(n, yaml.MappingNode) else l.construct_object(n))
L.construct_mapping = lambda self, node, deep=False: {self.construct_object(k, deep=True) if not isinstance(k, yaml.MappingNode) else str(k): self.construct_object(v, deep=True) for k, v in node.value}
doc = yaml.load(open(sys.argv[1]), Loader=L)
out = {}
for k, v in doc.items():
    if isinstance(k, str) and k.startswith('defscript '):
        hooks = [h.split()[1].split('(')[0] for h in v if h.startswith('defn ')]
        out[k.split()[1]] = {'props': v.get('props:', {}), 'emits': v.get('emits:', []), 'hooks': hooks}
print(json.dumps(out, indent=1))
