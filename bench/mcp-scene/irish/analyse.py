import json,sys,os
ROOT=os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
def guesses(o,path=''):
    if isinstance(o,dict):
        for k,v in o.items():
            if k in('guess','name','about') and path.split('.')[-1]!='new' or k in('text','query') :
                if isinstance(v,(str,list)) and not (k=='about' and False): yield (k,v)
            if isinstance(v,(dict,list)): yield from guesses(v,path+'.'+k)
    elif isinstance(o,list):
        for v in o: yield from guesses(v,path)
def isid(s): return isinstance(s,str) and len(s)==36 and s.count('-')==4
summary={}
for run in sys.argv[1:]:
    calls=[json.loads(l) for l in open(f'{ROOT}/runs/{run}/calls.jsonl')]
    real=[c for c in calls if c['tool']!='tools']
    tb=sum(len((c.get('result') or '').encode()) for c in real)
    tools={}
    for c in real: tools[c['tool']]=tools.get(c['tool'],0)+1
    unfiltered=sum(1 for c in real if c['tool']=='query' and not (c['arguments'] or {}).get('where') and not (c['arguments'] or {}).get('text'))
    lists=0; singles=0; forms=[]
    for i,c in enumerate(real):
        if c['tool'] not in('find','query','scene','browse'): continue
        try: res=json.loads(c['result'])
        except Exception: res={}
        for k,v in guesses(c['arguments'] or {}):
            vs=v if isinstance(v,list) else [v]
            if all(isid(x) for x in vs if isinstance(x,str)): continue
            if k=='about': kind='about'
            else: kind=k
            if isinstance(v,list) and kind!='about' and len(set(v))>1: lists+=1
            elif kind!='about': singles+=1
            st=res.get('status') or (f"count {res.get('count')}" if 'count' in res else ('error' if c.get('is_error') else '?'))
            used=res.get('used')
            if not used:
                for s in (res.get('resolved_as') or {}).get('slots',[]):
                    if s.get('used') and s.get('guess')==v: used=s['used']
            forms.append((i+1,c['tool'],kind,v,st,used,'base_form' in res))
    summary[run]=dict(calls=len(real),bytes=tb,tools=tools,unfiltered_query=unfiltered,lists=lists,singles=singles,errors=sum(1 for c in real if c.get('is_error')))
    print('##',run,json.dumps(summary[run],ensure_ascii=False))
    for f in forms: print('  ',f[0],f[1],f[2],json.dumps(f[3],ensure_ascii=False),'->',f[4],('used '+json.dumps(f[5],ensure_ascii=False)) if f[5] else '','[base_form note]' if f[6] else '')
json.dump(summary,open(f'{ROOT}/runs/summary.json','w'),indent=1)
