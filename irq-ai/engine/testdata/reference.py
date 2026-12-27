# Writes tiny.bin and tiny-tokenizer.bin (a random model, seed 7) and prints the
# tokens a NumPy implementation generates for each prompt: the expected values of
# crates/irq-cli/tests/engine.rs. Run from this directory: python3 reference.py hello "عراق abc"
import numpy as np, struct, sys
rng=np.random.default_rng(7)
dim,hidden,L,H,KVH,vocab,seq=16,40,2,4,2,300,32
hs=dim//H; kvd=KVH*hs
def r(*s): return (rng.standard_normal(s)*0.3).astype(np.float32)
W=dict(emb=r(vocab,dim),rms_att=(1+r(L,dim)),wq=r(L,dim,dim),wk=r(L,kvd,dim),wv=r(L,kvd,dim),wo=r(L,dim,dim),
  rms_ffn=(1+r(L,dim)),w1=r(L,hidden,dim),w2=r(L,dim,hidden),w3=r(L,hidden,dim),rms_f=(1+r(dim)),
  fr=r(seq,hs//2),fi=r(seq,hs//2),cls=r(vocab,dim))
with open('tiny.bin','wb') as f:
  f.write(struct.pack('<7i',dim,hidden,L,H,KVH,-vocab,seq))
  for k in ['emb','rms_att','wq','wk','wv','wo','rms_ffn','w1','w2','w3','rms_f','fr','fi','cls']:
    f.write(W[k].astype('<f4').tobytes())
# tokenizer
pieces=[b'<unk>',b'<s>',b'</s>']+[('<0x%02X>'%i).encode() for i in range(256)]
extra=[' ','a','b','c','d','e','h','l','o',' a',' h','he','ll','hell','hello',' hello','ab','abc','ع','ر','اق','عر','عراق']
for e in extra: pieces.append(e.encode())
while len(pieces)<vocab: pieces.append(('w%d'%len(pieces)).encode())
scores=[0.0]*3+[0.0]*256+[float(-i) for i in range(len(extra))]
scores=[s for s in scores]+[-100.0-i for i in range(vocab-len(scores))]
# give merges higher scores for longer
for i,e in enumerate(extra):
  scores[259+i]=float(len(e.encode()))*1.5 - i*0.01
with open('tiny-tokenizer.bin','wb') as f:
  f.write(struct.pack('<i',max(len(p) for p in pieces)))
  for p,s in zip(pieces,scores):
    f.write(struct.pack('<fi',s,len(p))); f.write(p)
P=[p.decode('utf8','replace') for p in pieces]
index={}
for i,p in enumerate(pieces):
  try: t=p.decode('utf8')
  except: continue
  index.setdefault(t,i)
def encode(text):
  ids=[1]
  if text: ids.append(index[' '])
  for c in text:
    if c in index: ids.append(index[c])
    else: ids += [b+3 for b in c.encode()]
  while True:
    best,bid,bat=-1e10,-1,-1
    for i in range(len(ids)-1):
      t=P[ids[i]]+P[ids[i+1]]
      if t in index and scores[index[t]]>best: best,bid,bat=scores[index[t]],index[t],i
    if bid<0: break
    ids=ids[:bat]+[bid]+ids[bat+2:]
  return ids
f32=np.float64
def rms(x,w): return w*(x/np.sqrt((x*x).mean()+1e-5))
def rope(v,pos):
  v=v.copy()
  for i in range(0,len(v),2):
    freq=1.0/(10000.0**((i%hs)/hs)); a=pos*freq; c,s=np.cos(a),np.sin(a)
    x0,x1=v[i],v[i+1]; v[i]=x0*c-x1*s; v[i+1]=x0*s+x1*c
  return v
Wd={k:v.astype(f32) for k,v in W.items()}
def forward(tok,pos,kc,vc):
  x=Wd['emb'][tok].copy()
  for l in range(L):
    xb=rms(x,Wd['rms_att'][l]); q=rope(Wd['wq'][l]@xb,pos); k=rope(Wd['wk'][l]@xb,pos); v=Wd['wv'][l]@xb
    kc[l][pos]=k; vc[l][pos]=v
    out=np.zeros(dim)
    for h in range(H):
      qh=q[h*hs:(h+1)*hs]; ko=(h//(H//KVH))*hs
      sc=np.array([qh@kc[l][t][ko:ko+hs] for t in range(pos+1)])/np.sqrt(hs)
      a=np.exp(sc-sc.max()); a/=a.sum()
      out[h*hs:(h+1)*hs]=sum(a[t]*vc[l][t][ko:ko+hs] for t in range(pos+1))
    x=x+Wd['wo'][l]@out
    xn=rms(x,Wd['rms_ffn'][l]); h1=Wd['w1'][l]@xn; h3=Wd['w3'][l]@xn
    x=x+Wd['w2'][l]@((h1/(1+np.exp(-h1)))*h3)
  return Wd['cls']@rms(x,Wd['rms_f'])
def decode(prev,t):
  p=pieces[t]
  s=P[t]
  if s.startswith('<0x') and s.endswith('>') and len(s)==6: return bytes([int(s[3:5],16)])
  if prev==1 and p[:1]==b' ': return p[1:]
  return p
def generate(prompt,steps):
  ids=encode(prompt); kc=[{} for _ in range(L)]; vc=[{} for _ in range(L)]
  out=b''; tok=1; pos=0; allt=[1]
  while pos<min(steps,seq):
    lg=forward(tok,pos,kc,vc)
    if pos+1<len(ids): nxt=ids[pos+1]
    else:
      nxt=int(np.argmax(lg))
      if nxt in (1,2): break
      out+=decode(tok,nxt)
    allt.append(nxt); tok=nxt; pos+=1
  return allt, prompt+out.decode('utf8','replace')
for pr in sys.argv[1:]:
  ids,text=generate(pr,20); print(ids); print(repr(text))
