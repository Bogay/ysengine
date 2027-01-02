const {chromium}=require('playwright'),fs=require('fs'),http=require('http');
(async()=>{const s=http.createServer((q,r)=>{r.setHeader('content-type','text/html');r.end('<p>x')}).listen(8123);
const b=await chromium.launch({args:['--enable-unsafe-webgpu','--use-webgpu-adapter=swiftshader','--enable-features=Vulkan']});const p=await b.newPage();await p.goto('http://localhost:8123/');
for(const f of ['gi-full','mesh-full']){const t=fs.readFileSync('/tmp/gi/'+f+'.wgsl','utf8');
console.log(f,JSON.stringify(await p.evaluate(async t=>{const a=await navigator.gpu?.requestAdapter();if(!a)return 'no adapter';const d=await a.requestDevice();const m=d.createShaderModule({code:t});return (await m.getCompilationInfo()).messages.map(x=>x.type+' '+x.lineNum+' '+x.message)},t)))}
await b.close();s.close()})()
