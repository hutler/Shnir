// Adapted from hutler/PSina c49e7d6 adapters/shnir/bridge.mjs (MIT, see LICENSE).
// Private Shnir backend. Only the operation closure and results cross the
// application boundary. Neither upstream tokens nor local session IDs do.
import {randomUUID} from 'node:crypto';
import {isDeepStrictEqual as same} from 'node:util';

const denied=()=>Object.assign(Error('Shnir access denied'),{code:'denied'});
function requireAccess(ok) { if(!ok) throw denied(); }
async function safe(fn) {
  try { return await fn(); }
  catch { throw denied(); }
}

export function scopes(project,details=false) {
  return [
    {object_type:'summary',object_id:project,operation:'summary.read'},
    {object_type:'project',object_id:project,operation:'operator'},
    {object_type:'project',object_id:project,operation:'raw.read'},
    ...(details?[{object_type:'project',object_id:project,operation:'detail.read'}]:[]),
  ];
}

const inputs=new Map([['summary',[]],['detail',['issue']],['search',['q']],['export',[]],
  ['dump',['event','file']],['attachment',['event','file']],['file',['event','file']]]);
const pin=r=>JSON.stringify([r.request_id,r.version,r.object_type,r.object_id,r.operation]);

export function bridge({installation,project,call,details=false,projectId,clientId}) {
  const [summary,operator,raw,detail]=scopes(project,details);
  const scope={installation,project};
  let binding,proof,epoch=0;
  async function identify(key) {
    proof=null;
    const {actor}=await call('identify',{...scope,key});
    requireAccess(actor);
    proof={actor,key,until:Date.now()+300000};
    return actor;
  }
  async function link(actor,subject) {
    const saved=proof;
    proof=null;
    requireAccess(saved && saved.actor===actor && saved.until>Date.now());
    const ref={...scope,actor,subject};
    requireAccess((await call('link',{...ref,key:saved.key})).actor===actor);
    binding=ref;
  }
  // A restart never establishes a link. Only a previously proven exact tuple may resume.
  async function resume(actor,subject) {
    const ref={...scope,actor,subject}
    const result=await call('resume',ref)
    requireAccess(result.actor===actor)
    binding=ref
    return result.mode
  }
  async function mode(value,pilot=[]) {
    requireAccess(binding && (value!=='pilot' || same(pilot,[binding.actor])));
    epoch++;
    proof=null;
    requireAccess((await call('mode',{...binding,mode:value})).mode===value);
  }
  function context(site) {
    requireAccess(binding && site.installation===installation && site.local_project===project &&
      site.local_id===binding.actor && site.subject===binding.subject);
    requireAccess((!clientId||clientId===site.clientId)&&(!projectId||projectId===site.project));
    return binding;
  }
  async function login(site,credentials) {
    const {claims,accessToken}=credentials;
    const ref=context(site),client=site.client,version=epoch;
    const pinnedProject=site.project,pinnedClient=site.clientId,issuer=site.issuer,rp=site.rp;
    const human=v=>v.kind===undefined||v.kind==='human';
    requireAccess(human(credentials)&&human(claims)&&claims.sub===ref.subject&&claims.azp===pinnedClient);
    if(details)requireAccess(claims.iss===issuer&&issuer&&pinnedClient&&
      (claims.aud===pinnedClient||same(claims.aud,[pinnedClient]))&&
      Number.isSafeInteger(claims.exp)&&claims.exp*1000>Date.now());
    const info=await rp.userinfo(accessToken);
    requireAccess(human(info)&&info.sub===ref.subject);
    const grants=()=>{
      requireAccess(context(site)===ref&&site.project===pinnedProject&&site.clientId===pinnedClient);
      requireAccess(version===epoch && site.client===client);
      const state=client.state();
      requireAccess(!state.pendingAck && !state.reconcile);
      if(details)requireAccess(site.rp===rp&&site.issuer===issuer&&state.installation===installation&&
        (!site.kind||site.kind==='shnir')&&(state.mode==='managed'||
        state.mode==='pilot'&&state.pilot.includes(ref.actor)));
      return state.assignments.filter(r=>r.local_id===ref.actor && r.principal_id===ref.subject &&
        r.local_project===project && r.project_id===site.project && Date.parse(r.expires_at)>Date.now());
    };
    const initial=new Set(grants().map(pin));
    const expires=claims.exp*1000;
    const assigned=t=>t&&grants().some(r=>initial.has(pin(r))&&r.object_id===t.object_id&&
      r.object_type===t.object_type&&r.operation===t.operation&&
      (t!==detail||human(r)&&r.local_role==='detail.read'&&r.request_id&&Number.isSafeInteger(r.version)&&r.version>0&&
        (r.installation_id===undefined||r.installation_id===installation)));
    async function check(targets) {
      // No offline read cache for this path, especially for raw data.
      const until=Math.min(expires,Date.now()+5000);
      for(const t of targets) {
        requireAccess(assigned(t));
        requireAccess(await site.check(accessToken,t));
      }
      requireAccess(Date.now()<until&&targets.every(assigned));
      return until;
    }
    const entry=assigned(summary)?summary:detail;
    const start=await check([entry]);
    const opened=await call('sign-in',{...ref,request_id:randomUUID(),until:start,
      expires:claims.exp});
    requireAccess(opened.actor===ref.actor && opened.source==='psina' && opened.session);
    async function run(op,args={}) {
      return safe(async()=>{
        const fields=structuredClone(args),keys=inputs.get(op);
        requireAccess(keys && Object.getPrototypeOf(fields)===Object.prototype &&
          Object.keys(fields).length===keys.length && keys.every(k=>typeof fields[k]==='string'));
        if(op==='detail'){
          requireAccess(detail&&/^[a-f0-9]{32}$/.test(fields.issue));
          const invoke=(name,until)=>call(name,{...fields,...ref,session:opened.session,detail:true,
            until,request_id:randomUUID()});
          const until=await check([detail]);
          const card=await invoke('detail',until);
          requireAccess(Date.now()<until&&card.issue_id===fields.issue);
          // Neither a stale issuer snapshot nor a local archive during the
          // online recheck may release an already fetched card.
          const deadline=await check([detail]);
          const current=await invoke('detail-confirm',deadline);
          requireAccess(same(card,current)&&assigned(detail)&&Date.now()<deadline);
          return {installation_id:installation,project_id:pinnedProject,local_project:project,
            issue_id:card.issue_id,kind:card.kind,status:card.status,severity:card.severity,
            count:card.count,revision:card.revision,first_seen:card.first_seen,last_seen:card.last_seen};
        }
        const sensitive=op==='dump' || op==='attachment' || op==='file';
        const targets=sensitive?[summary,operator,raw]:[summary];
        const until=await check(targets);
        const result=await call(op,{...fields,...ref,session:opened.session,operator:sensitive,
          raw:sensitive,until,request_id:randomUUID()});
        requireAccess(Date.now()<until);
        if(sensitive) await check(targets);
        return result;
      });
    }
    function open(path) {
      return safe(()=>{
        const parts=/^\/api\/v1\/projects\/([\w.-]+)\/events\/([\w.-]+)\/attachments\/([\w.-]+)$/.exec(path);
        requireAccess(parts && parts[1]===project);
        return run('file',{event:parts[2],file:parts[3]});
      });
    }
    return {actor:opened.actor,source:opened.source,run,open,
      detailOnly:entry===detail,canDetail:Boolean(assigned(detail))};
  }

  // The agent never receives a personal login. Accept one named tool, exactly
  // one mapped project and empty parameters, including on repeated requests.
  async function tool(site,name,fields,proof) {
    return safe(async()=>{
      const ref=context(site);
      requireAccess(name==='shnir_summary' && same(fields,{project}));
      const started=Date.now();
      const d=await site.send({action:'machine',proof});
      const p=d.payload;
      requireAccess(d.ok && d.kind==='agent' && d.owner_id===ref.subject && d.decision_id &&
        p.action==='reserve' && p.installation===installation && p.project_id===site.project &&
        p.operation===summary.operation && p.object_id===project && p.object_type==='summary' &&
        same(p.params,{}) && Number.isInteger(d.ttl_ms) && d.ttl_ms>0 && d.ttl_ms<=5000);
      const until=started+d.ttl_ms;
      requireAccess(Date.now()<until);
      const data=await call('agent.summary',{...ref,executor_id:p.executor_id,request_id:p.request_id,until});
      const ack=await site.send({action:'machine-result',request_id:p.request_id,
        decision_id:d.decision_id,outcome:'completed',receipt_id:randomUUID()});
      requireAccess(ack.ok && ack.late===false && Date.now()<until);
      return data;
    });
  }
  return {identify,link,resume,mode,details,signIn:(site,credentials)=>safe(()=>login(site,credentials)),tool};
}
