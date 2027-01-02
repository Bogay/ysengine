// bake TOWN.bin OUT_PREFIX night(0|1) glow_boost [ref_rays]: light grid + exact per-pixel picture, both as pictures the game reads.
use rayon::prelude::*; use std::time::Instant;
type V=[f32;3];
fn add(a:V,b:V)->V{[a[0]+b[0],a[1]+b[1],a[2]+b[2]]} fn sub(a:V,b:V)->V{[a[0]-b[0],a[1]-b[1],a[2]-b[2]]}
fn mul(a:V,k:f32)->V{[a[0]*k,a[1]*k,a[2]*k]} fn had(a:V,b:V)->V{[a[0]*b[0],a[1]*b[1],a[2]*b[2]]}
fn dot(a:V,b:V)->f32{a[0]*b[0]+a[1]*b[1]+a[2]*b[2]} fn cross(a:V,b:V)->V{[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]}
fn norm(a:V)->V{mul(a,1./dot(a,a).sqrt().max(1e-12))}
#[derive(Clone,Copy)] struct Tri{a:V,e1:V,e2:V,n:V,c:V,g:V}
#[derive(Clone,Copy)] struct Node{lo:V,hi:V,l:u32,n:u32}
struct Bvh{nodes:Vec<Node>,tris:Vec<Tri>}
fn bounds(t:&Tri)->(V,V){let b=add(t.a,t.e1);let c=add(t.a,t.e2);let mut lo=t.a;let mut hi=t.a;for i in 0..3{lo[i]=t.a[i].min(b[i]).min(c[i]);hi[i]=t.a[i].max(b[i]).max(c[i])}(lo,hi)}
fn cen(t:&Tri)->V{let (l,h)=bounds(t);mul(add(l,h),0.5)}
fn area(lo:V,hi:V)->f32{let d=sub(hi,lo);d[0]*d[1]+d[1]*d[2]+d[2]*d[0]}
fn grow(a:&mut (V,V),b:(V,V)){for i in 0..3{a.0[i]=a.0[i].min(b.0[i]);a.1[i]=a.1[i].max(b.1[i])}}
const E0:(V,V)=([1e30;3],[-1e30;3]);
impl Bvh{fn new(mut tris:Vec<Tri>)->Bvh{let mut nodes=vec![Node{lo:[0.;3],hi:[0.;3],l:0,n:0}];let mut st=vec![(0usize,0usize,tris.len())];
 while let Some((k,s,e))=st.pop(){let mut b=E0;let mut cb=E0;for t in &tris[s..e]{grow(&mut b,bounds(t));let c=cen(t);grow(&mut cb,(c,c))}
  nodes[k].lo=b.0;nodes[k].hi=b.1;let n=e-s;let ax=(0..3).max_by(|&i,&j|(cb.1[i]-cb.0[i]).total_cmp(&(cb.1[j]-cb.0[j]))).unwrap();let w=cb.1[ax]-cb.0[ax];
  if n<=4||w<1e-6{nodes[k].l=s as u32;nodes[k].n=n as u32;continue}
  const B:usize=12;let bin=|t:&Tri|(((cen(t)[ax]-cb.0[ax])/w*B as f32) as usize).min(B-1);let mut bb=[E0;B];let mut cnt=[0;B];
  for t in &tris[s..e]{let i=bin(t);grow(&mut bb[i],bounds(t));cnt[i]+=1}
  let mut best=(f32::MAX,1);for i in 1..B{let (mut l,mut r)=(E0,E0);let (mut nl,mut nr)=(0,0);for j in 0..B{if cnt[j]==0{continue}if j<i{grow(&mut l,bb[j]);nl+=cnt[j]}else{grow(&mut r,bb[j]);nr+=cnt[j]}}
   if nl==0||nr==0{continue}let c=area(l.0,l.1)*nl as f32+area(r.0,r.1)*nr as f32;if c<best.0{best=(c,i)}}
  let sl=&mut tris[s..e];let mut m=0;for i in 0..n{if bin(&sl[i])<best.1{sl.swap(i,m);m+=1}} if m==0||m==n{m=n/2}
  let l=nodes.len();nodes.push(nodes[k]);nodes.push(nodes[k]);nodes[k].l=l as u32;nodes[k].n=0;st.push((l,s,s+m));st.push((l+1,s+m,e))}
 Bvh{nodes,tris}}
 fn hit(&self,o:V,d:V,mut far:f32,any:bool)->Option<(f32,usize)>{let inv=[1./d[0],1./d[1],1./d[2]];let mut st=[0u32;64];let mut sp=1;let mut r=None;
  let bx=|n:&Node,far:f32|{let(mut a,mut b)=(0f32,far);for i in 0..3{let x=(n.lo[i]-o[i])*inv[i];let y=(n.hi[i]-o[i])*inv[i];a=a.max(x.min(y));b=b.min(x.max(y))}if a<=b{a}else{f32::MAX}};
  while sp>0{sp-=1;let n=&self.nodes[st[sp] as usize];if n.n>0{for i in n.l..n.l+n.n{let t=&self.tris[i as usize];let p=cross(d,t.e2);let det=dot(t.e1,p);if det.abs()<1e-12{continue}let q=1./det;let s=sub(o,t.a);let u=dot(s,p)*q;if u<0.||u>1.{continue}let c=cross(s,t.e1);let v=dot(d,c)*q;if v<0.||u+v>1.{continue}let h=dot(t.e2,c)*q;if h>1e-3&&h<far{far=h;r=Some((h,i as usize));if any{return r}}}continue}
   let (l,rr)=(n.l,n.l+1);let (a,b)=(bx(&self.nodes[l as usize],far),bx(&self.nodes[rr as usize],far));
   if a<=b{if b<f32::MAX{st[sp]=rr;sp+=1}if a<f32::MAX{st[sp]=l;sp+=1}}else{if a<f32::MAX{st[sp]=l;sp+=1}if b<f32::MAX{st[sp]=rr;sp+=1}}}
  r}}
struct Rng(u32);impl Rng{fn f(&mut self)->f32{self.0^=self.0<<13;self.0^=self.0>>17;self.0^=self.0<<5;(self.0>>8) as f32/16777216.}}
fn seed(a:u32)->Rng{let mut x=a.wrapping_mul(0x9E3779B9)^0x5bd1e995;x^=x>>15;x=x.wrapping_mul(0x85ebca6b);x^=x>>13;Rng(x|1)}
fn cosine(n:V,r:&mut Rng)->V{let u=r.f()*6.2831853;let z=r.f()*2.-1.;let s=(1.-z*z).max(0.).sqrt();norm(add(mul(n,1.0001),[s*u.cos(),z,s*u.sin()]))}

const N:[usize;3]=[32,12,32];
struct W{b:Bvh,sun:V,sunc:V,amb:V,sky:[V;3],k:f32,lamps:Vec<[f32;12]>}
impl W{
 fn miss(&self,d:V)->V{if self.k<=0.{return self.amb}let (o,t)=if d[1]>=0.{(self.sky[0],d[1])}else{(self.sky[2],-d[1])};let t=t.sqrt();mul(add(mul(self.sky[1],1.-t),mul(o,t)),self.k)}
 fn direct(&self,p:V,n:V)->V{let c=dot(n,self.sun);let mut s=if c<=0.||self.b.hit(add(p,mul(n,0.02)),self.sun,900.,true).is_some(){[0.;3]}else{mul(self.sunc,c)};
  for l in &self.lamps{let to=sub([l[0],l[1],l[2]],p);let d=dot(to,to).sqrt();let f=(1.-d/l[3]).max(0.);if f==0.{continue}let w=mul(to,1./d.max(1e-6));let b=((-dot(w,[l[8],l[9],l[10]])-l[11])*l[7]).clamp(0.,1.);s=add(s,mul([l[4],l[5],l[6]],f*f*dot(n,w).max(0.)*b*b*(3.-2.*b)))}s}
 fn path(&self,mut p:V,mut n:V,r:&mut Rng,first:Option<V>)->V{let mut s=[0.;3];let mut thr=[1f32;3];for b in 0..4{let d=if b==0&&first.is_some(){first.unwrap()}else{cosine(n,r)};match self.b.hit(p,d,900.,false){None=>{return add(s,had(thr,self.miss(d)))}Some((h,t))=>{let t=&self.b.tris[t];let nn=if dot(t.n,d)>0.{mul(t.n,-1.)}else{t.n};let q=add(add(p,mul(d,h)),mul(nn,0.01));s=add(s,had(thr,add(t.g,had(t.c,self.direct(q,nn)))));thr=had(thr,t.c);p=q;n=nn}}}s}}
fn half(x:f32)->u16{let b=x.max(0.).min(60000.).to_bits();let e=((b>>23)&255) as i32-112;if e<=0{return 0}((e as u32)<<10|((b>>13)&1023)) as u16}
fn save(path:&str,px:&[[f32;4]]){let d:Vec<u8>=px.iter().flat_map(|p|p.iter().flat_map(|x|half(*x).to_le_bytes()).collect::<Vec<_>>()).collect();std::fs::write(path,d).unwrap()}
fn main(){let a:Vec<String>=std::env::args().collect();let raw=std::fs::read(&a[1]).unwrap();let rr:usize=a[3].parse().unwrap();
 let f:Vec<f32>=raw.chunks_exact(4).map(|c|f32::from_le_bytes(c.try_into().unwrap())).collect();let v=|i:usize|[f[i],f[i+1],f[i+2]];
 let base=64+768;let tris:Vec<Tri>=(0..(f.len()-base)/16).map(|k|{let o=base+k*16;let a=v(o);let e1=sub(v(o+3),a);let e2=sub(v(o+6),a);Tri{a,e1,e2,n:norm(cross(e1,e2)),c:v(o+9).map(|x|x.min(0.95)),g:v(o+12)}}).filter(|t|dot(cross(t.e1,t.e2),cross(t.e1,t.e2))>1e-14).collect();
 let t0=Instant::now();let nt=tris.len();let b=Bvh::new(tris);println!("{} triangles, tree {:.0} ms, {} lamps",nt,t0.elapsed().as_secs_f32()*1e3,f[39]);
 let w=W{b,sun:norm(mul(v(8),-1.)),sunc:v(11),amb:v(14),sky:[v(17),v(20),v(23)],k:f[26],lamps:(0..f[39] as usize).map(|k|f[64+k*12..76+k*12].try_into().unwrap()).collect()};
 let t0=Instant::now();let (aw,ah)=(N[0]*N[1],N[2]*12);let rays=64;
 let px:Vec<[f32;4]>=(0..aw*ah).into_par_iter().map(|i|{let(x,y)=(i%aw,i/aw);let l=y/(N[2]*6);let fc=(y/N[2])%6;let s=f[27+l];let o=v(33+l*3);let p=add(o,mul([(x%N[0]) as f32,(x/N[0]) as f32,(y%N[2]) as f32],s));let mut ax=[0.;3];ax[fc/2]=if fc%2==0{1.}else{-1.};
  let mut r=seed(i as u32);let mut r0=seed((x+aw*(y%N[2])+aw*ah*l) as u32);let mut back=0;for _ in 0..64{let z=r0.f()*2.-1.;let a=r0.f()*6.2831853;let q=(1.-z*z).sqrt();let d=[q*a.cos(),z,q*a.sin()];if let Some((_,t))=w.b.hit(p,d,60.,false){if dot(w.b.tris[t].n,d)>0.{back+=1}}}
  let k=(1.-(back as f32/64.-0.25)/0.2).clamp(0.001,1.);let mut c=[0.;3];for _ in 0..rays{let d=cosine(ax,&mut r);c=add(c,w.path(p,ax,&mut r,Some(d)))}let c=mul(c,k/rays as f32);[c[0],c[1],c[2],k]}).collect();save(&format!("{}-grid.bin",a[2]),&px);println!("grid {:.1} s",t0.elapsed().as_secs_f32());
 if rr==0{return}
 let t0=Instant::now();let(wd,hd)=(960usize,540usize);let(eye,tgt,fov)=(v(0),v(3),f[6]);let fw=norm(sub(tgt,eye));let rt=norm(cross(fw,[0.,1.,0.]));let up=cross(rt,fw);let k=(fov.to_radians()/2.).tan();
 let px:Vec<[f32;4]>=(0..wd*hd).into_par_iter().map(|i|{let u=(((i%wd) as f32+0.5)/wd as f32*2.-1.)*k*wd as f32/hd as f32;let y=(1.-((i/wd) as f32+0.5)/hd as f32*2.)*k;let d=norm(add(fw,add(mul(rt,u),mul(up,y))));let o=add(eye,mul(d,f[7]/dot(d,fw)));
  let Some((h,t))=w.b.hit(o,d,3600.,false)else{return [w.amb[0],w.amb[1],w.amb[2],1.]};let t=&w.b.tris[t];let n=if dot(t.n,d)>0.{mul(t.n,-1.)}else{t.n};let p=add(add(o,mul(d,h)),mul(n,0.01));let mut r=seed(i as u32);let mut s=[0.;3];for _ in 0..rr{s=add(s,w.path(p,n,&mut r,None))}let s=mul(s,1./rr as f32);[s[0],s[1],s[2],1.]}).collect();
 save(&format!("{}-ref.bin",a[2]),&px);println!("picture {:.1} s",t0.elapsed().as_secs_f32());}
