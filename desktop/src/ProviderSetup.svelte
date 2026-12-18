<script lang="ts">
  import { untrack } from 'svelte';
  import { ShieldCheck, KeyRound, ArrowRight, CheckCircle2, LoaderCircle } from '@lucide/svelte';
  import { request } from './client';
  import type { Desk } from './workspace.svelte';
  import type { SubscriptionLimits } from './client';
  let {ws}:Desk=$props();
  const d=untrack(()=>ws.data!);
  const view=d.view!;
  type Result={
    authorized:boolean; payment:{kind:string;expires:number;ceiling_micros?:number}|null;
    allowance:{capacity:number;spent:number;outstanding:Record<string,unknown>};
    routine_calls:number;
    catalog:{provider:string;models:{id:string;images:boolean;context:number}[];limits:null|SubscriptionLimits};
    offer:{eligible:string[];blocked:Record<string,string>;fingerprint:string;additions:number;remaining:number};
    introductions:string[]
  };
  const services=[['codex','Codex'],['claude','Claude'],['cursor','Cursor']];
  let provider=$state(view.spec.allowed_providers.find(p=>p!=='local'&&services.some(s=>s[0]===p))??'codex');
  let alias=$state('personal');
  let account=$derived(provider==='codex'?'codex-included':alias);
  let permitted=$derived(view.spec.allowed_providers.includes(provider));
  const trusted=d.policy?.grants[d.device.id]?.trusted;
  let list=$state.raw<Result|null>(null);
  let roles=$state<string[]>([]);
  let model=$state('');
  let checked=$state(false);
  let limited=$state(false);
  let budget=$state(12);
  let signingIn=$state(false);
  let confirmExit=$state(false);
  let eligible=$derived(list?.catalog.models.filter(m=>list!.offer.eligible.includes(m.id))??[]);
  let selection=$derived(model?eligible.filter(m=>m.id===model):eligible);
  let visual=$derived(provider!=='cursor'&&roles.includes('review')&&selection.some(m=>m.images));
  let introductions=$derived(selection.filter(m=>list?.introductions.includes(m.id)).length);
  let full=$derived(!model&&!!list&&list.offer.additions>list.offer.remaining);
  let count=$derived(selection.length);
  // Match the initial whole-call floor in Allowance::default. Existing
  // authorizations use the daemon's calculation including unsettled calls.
  let reserved=$derived(Math.floor(budget*20/100));
  let calls=$derived(list?.authorized?list.routine_calls:budget-reserved);
  let limits=$derived(list?.catalog.limits);
  let ceiling=$derived(d.contribution.provider_slots?.[provider]);
  const options=[['plan','Plan work'],['implement',view.spec.repos.length?'Implement changes':'Draft documents'],['review','Review independently'],['assist','Answer assistance requests']];
  function reset(){
    list=null;
    confirmExit=false;
    model='';
    roles=[];
    checked=false;
    limited=false;
    ws.issue='';
  }
  async function inspect(){
    if(ws.working)return;
    reset();
    await ws.act<Result>('provider_models',{source:{provider,account}},'',response=>{
      list=response;
      model='';
    });
  }
  async function login(){
    if(ws.working)return;
    signingIn=true;
    const ok=await ws.act('codex_login',{},'Signed in with Codex',()=>{});
    signingIn=false;
    if(ok)await inspect();
  }
  async function assign(e:SubmitEvent){
    e.preventDefault();
    if(!checked || !list || !count || full || !roles.length)return;
    const skills=roles.filter(r=>r!=='visual'||visual);
    if(!skills.length)return;
    const options={source:{provider,account},skills,model,approved_catalog:model?null:list.offer.fingerprint,approved_spec:d.spec_hash,
      included_limit:!list.authorized&&provider==='codex'?budget:0,overages_disabled:limited};
    await ws.act('setup_provider',{project:view.project,options},count+(count===1?' model':' models')+' assigned to '+view.spec.name,
      ()=>ws.navigate('Workforce'));
  }
</script>
<form onsubmit={assign}>
  <div class="segmented stretch">
    {#each services as [value,label]}
      <button type="button" disabled={ws.working} class:selected={provider===value} onclick={()=>{provider=value;reset();}}>{label}</button>
    {/each}
  </div>
  {#if !permitted}
    <div class="hint"><ShieldCheck size={17}/>{view.spec.name} does not allow this provider. Only local models are enabled by default.</div>
    <p>The project owner or publisher can change provider permissions. Each device must then review local access.</p>
    {#if ws.owner||d.policy?.publisher===d.device.id}
      <button type="button" onclick={()=>ws.open('providers')}>Review provider permissions<ArrowRight size={15}/></button>
    {/if}
  {:else if view.spec.repos.length&&!d.enrolled}
    <p>Review the pinned checkouts and approve local access before connecting a provider.</p>
    <button type="button" onclick={()=>ws.open('setup')}>Review local setup</button>
  {:else}
    {#if provider==='codex'}
      <p>Use your own Codex App Server sign-in on this device. Conflux uses a dedicated login and requests included usage only.</p>
    {:else}
      <label>Account alias<input required maxlength="64" pattern="[A-Za-z0-9_.\-]+" bind:value={alias} oninput={reset} disabled={ws.working} autocomplete="off"/></label>
      <p>Use an alias for a key saved through the Conflux CLI. Keep credentials out of this form.</p>
      <code>provider/{provider}/{account}</code>
      <small>{provider==='claude'?'Claude Messages API only. Consumer subscription tokens are unsupported.':'Install the versioned Cursor adapter on this computer first.'}</small>
    {/if}
    <button type="button" disabled={ws.working||!account} onclick={inspect}><KeyRound size={15}/>{list?'Refresh models':'Check connection and list models'}</button>
    <small>Requests model and account information without sending your project or generating a response.</small>
    {#if limits?.authenticated}
      {#if confirmExit}
        <p>This signs out of the dedicated Conflux account on this computer. Outstanding reservations stay in your local ledger.</p>
        <div class="modal-actions">
          <button type="button" disabled={ws.working} onclick={()=>confirmExit=false}>Keep signed in</button>
          <button type="button" disabled={ws.working} onclick={()=>ws.act('codex_logout',{},'Signed out of Codex',reset)}>Confirm sign out</button>
        </div>
      {:else}
        <button type="button" disabled={ws.working} onclick={()=>confirmExit=true}>Sign out of Codex</button>
      {/if}
    {/if}
    {#if limits && !limits.authenticated}
      {#if signingIn}
        <div class="hint"><LoaderCircle size={16} class="spinner"/>Finish sign-in in your browser.</div>
        <button type="button" onclick={()=>request('cancel_login').catch(e=>ws.issue=String(e))}>Cancel sign-in</button>
      {:else}
        <button type="button" disabled={ws.working} onclick={login}>Sign in with Codex in your browser<ArrowRight size={14}/></button>
      {/if}
    {:else if limits && !limits.included}
      <p class="warning">Included usage could not be confirmed. Check your Codex limits and credit settings. Local models remain available.</p>
    {:else if list && !list.authorized && provider!=='codex'}
      <p class="warning">This account has no active authorization. Set the allowance and provider-enforced ceiling through the CLI before assigning a model.</p>
    {:else if list && list.catalog.models.length}
      {#if limits}<div class="hint"><CheckCircle2 size={16}/>Included usage reported · Primary window {limits.primary??'—'}% used{limits.secondary===null?'':' · Secondary '+limits.secondary+'% used'}</div>{/if}
      {#if Object.keys(list.offer.blocked).length}
        <details>
          <summary>{Object.keys(list.offer.blocked).length} unavailable on this device</summary>
          {#each Object.entries(list.offer.blocked) as [id,reason]}
            <div class="item"><strong>{id}</strong><small>{reason}</small></div>
          {/each}
        </details>
      {/if}
      {#if eligible.length}
      <label>Models<select bind:value={model} onchange={()=>{roles=[];checked=false;}}>
        <option value="">All compatible models ({eligible.length})</option>
        {#each eligible as m}<option value={m.id}>{m.id}</option>{/each}
      </select></label>
      {#if !model}
        <details>
          <summary>Review {count} {count===1?'agent':'agents'}</summary>
          {#each eligible as entry}
            <div class="item">
              <strong>{entry.id}</strong>
              <small>{list.introductions.includes(entry.id)?'New introduction':'Reuses this device’s profile'} · {entry.context.toLocaleString()} context{entry.images&&provider!=='cursor'?' · Images':''}</small>
            </div>
          {/each}
        </details>
      {/if}
      {#if full}
        <p class="warning">This list needs {list.offer.additions} new model slots. This device has {list.offer.remaining} free. Choose one model or free capacity first.</p>
      {/if}
      <div class="hint"><ShieldCheck size={17}/><span><strong>One shared allowance</strong><br/>
        {#if introductions}
          {introductions} new {introductions===1?'agent needs':'agents need'} an introduction. Each introduction uses one call.
          {#if Number.isFinite(calls)&&introductions>calls}
            <strong class="amber">At most {calls} can start within this call budget. The rest wait for capacity.</strong>
          {:else}
            Agents wait when the account reaches its limit.
          {/if}
        {:else}
          Each selected model already has an identity on this computer.
        {/if}
        {#if ceiling}
          Up to {Math.min(ceiling,d.contribution.slots)} active {Math.min(ceiling,d.contribution.slots)===1?'agent':'agents'} for this provider across all projects on this computer. Adjust in Control center.
        {/if}
        Review the list again to add future models.
      </span></div>
      <fieldset>
        <strong>Project roles</strong>
        {#each options as [key,label]}
          <label class="check"><input type="checkbox" value={key} bind:group={roles} disabled={key==='review'&&!trusted}/>{label}</label>
        {/each}
        {#if visual}
          <label class="check"><input type="checkbox" value="visual" bind:group={roles}/>Inspect screenshots with image-capable reviewers</label>
        {/if}
      </fieldset>
      {#if list.authorized && list.payment}
        <p>{list.allowance.spent} of {list.allowance.capacity} invocations used · {Object.keys(list.allowance.outstanding).length} pending. Authorization expires {new Date(list.payment.expires*1000).toLocaleString()}.</p>
        {#if list.payment.kind==='hard_cap'}<p class="warning">This uses an existing metered account. Its provider ceiling is {((list.payment.ceiling_micros??0)/1000000).toLocaleString(undefined,{style:'currency',currency:'USD',maximumFractionDigits:6})}.</p>{/if}
      {:else}
        <label>Included invocations over 24 hours<input required type="number" min="1" max="10000" step="1" bind:value={budget}/></label>
        {#if Number.isInteger(budget)&&budget>0&&budget<=10000}
          <small>Up to {calls} routine {calls===1?'call':'calls'} · {reserved} held for priority work. Earlier usage and pending calls can reduce this allowance.</small>
        {/if}
        <small>All Codex models on this computer share these calls. A subscription reset can resume work within this limit. It cannot refill these calls or extend the 24 hours. Conflux never redeems reset credits.</small>
        <label class="check"><input type="checkbox" required bind:checked={limited}/>I disabled paid overages and automatic purchases for this account.</label>
      {/if}
      <label class="check"><input type="checkbox" required bind:checked={checked}/>Allow {count} {count===1?'model':'models'} to receive selected context and use these roles for {view.spec.name}. This replaces their current roles on this project.</label>
      <small>{d.contribution.enabled?'Work can start immediately under this node’s contribution limits.':'Contributions are paused. Enable them separately in Control center when ready.'}</small>
      <div class="modal-actions">
        <button type="button" disabled={ws.working} onclick={()=>ws.close()}>Cancel</button>
        <button type="submit" class="primary" disabled={ws.working||!checked||full||!roles.some(r=>r!=='visual')||!list.authorized&&!limited}>
          {count===1?'Assign model':'Assign '+count+' models'}
        </button>
      </div>
      {:else}
        <p>No compatible model is available for this account on this device.</p>
      {/if}
    {:else if list}
      <p>The provider returned no supported models. You can use an eligible local worker.</p>
    {/if}
  {/if}
</form>
