#!/usr/bin/env python3
# mk.py OUT SCENE VARIANT [GI-OPTS]   a copy of Strideyard that starts in SCENE and lights it as VARIANT: now, sky, ao, gi, giao
import sys,shutil
out,scene,var=sys.argv[1:4]; opts=sys.argv[4] if len(sys.argv)>4 else '{}'; hud='--hud' in sys.argv
src='/home/user/bogay/gay-engine-examples/strideyard'
shutil.rmtree(out,ignore_errors=True);shutil.copytree(src,out,ignore=shutil.ignore_patterns('tests','saves'))
cam=lambda d:'assoc(s "cam" merge(s.cam %s))'%d
W=lambda h:'s =: assoc(s "weather" assoc(s.weather "hour" %s "day" 100000 "next" 9999))'%h
S={
 # two that fight by day, seen from low
 'fight':['s =: call-foe(change-mode(to-yard(s0) 5))',W(0.38),'=>: '+cam('{"yaw" 2.6 "pitch" 0.1 "dist" 26}')],
 # the title's picture: somebody on foot in the shade
 'foot':['s =: to-title(s0)','=>: s'],
 # the yard with a walking giant, the sun behind
 'giant':['s =: to-yard(s0)',W(0.33),'=>: '+cam('{"yaw" -1.2 "pitch" 0.02 "dist" 24}')],
 # the town's street by night
 'night':['s =: call-foe(change-mode(to-yard(s0) 5))',W(0.95),'=>: '+cam('{"yaw" 2.6 "pitch" 0.12 "dist" 30}')],
 'dusk':['s =: call-foe(change-mode(to-yard(s0) 5))',W(0.735),'=>: '+cam('{"yaw" 2.6 "pitch" 0.1 "dist" 26}')],
 # on foot before a shop
 'shop':['s1 =: to-tale(s0)','p =: STORES.1','f =: p.front','q =: turn2(p.yaw 0 6.5)','s =: assoc(s1 "crew" assoc(s1.crew "at" foot-point(s1.heights v3((p.x + q.0) 0 (p.z + q.1))) "yaw" (p.yaw + 3.14)))',W(0.4),'=>: assoc(s "cam" merge(s.cam hash-map("at" s.crew.at "yaw" (p.yaw + 0.5) "pitch" 0.12 "stroll" 9)))'],
 # the battleship stands over the yard at noon
 'ship':['s =: call-ship(change-mode(to-yard(s0) 5))',W(0.45),'=>: assoc(s "watch" "up")'],
 # the generated mining land
 'wilds':['s =: to-wilds(s0)','=>: '+'assoc(s "cam" merge(s.cam {"yaw" 2.0 "pitch" 0.15}))'],
}[scene]
p=out+'/main.ys';t=open(p).read()
t=t.replace('defn init(env):','defn gi-start(s0):\n  '+'\n  '.join(S)+'\n\ndefn init(env):',1)
t=t.replace('apply(fx to-title(hash-map(','apply(fx gi-start(hash-map(',1)
t=t.replace('requires: [shape, schema, creation]','requires: [shape, schema, creation, postfx]')
open(p,'w').write(t)
light={'now':'c','ao':'c','sky':'assoc(c "ambient" {"sky" 0.3})','gi':'assoc(c "gi" %s)'%opts,'giao':'assoc(c "gi" %s)'%opts,'two':'assoc(c "gi" {"rate" -1})','twoao':'assoc(c "gi" {"rate" -1})','skygi':'assoc(c "gi" %s "ambient" {"sky" 0.3})'%opts}[var]
p=out+'/src/60-view.ys';t=open(p).read()
t=t.replace('with-halo(mapv(blaze world(s))','with-halo(gi-lit(mapv(blaze world(s)))',1)
if not hud: t=t.replace('least-light(s)) hud(s))))','least-light(s)))))',1)
t=t.replace('defn view(s0):','defn gi-lit(cs): mapv((fn [c] if((c.light3d && c.shadows) %s c)) cs)\ndefn view(s0):'%light,1)
open(p,'w').write(t)
if 'ao' in var:
  p=out+'/src/83-halo.ys';t=open(p).read()
  t=t.replace('vec(concat(cs vector({"post" "glints"','vec(concat(cs postfx/posts({"ao" {"radius" 1.2 "distance" 120 "strength" 1.3}}) vector({"post" "glints"',1);assert 'postfx/posts' in t;open(p,'w').write(t)
