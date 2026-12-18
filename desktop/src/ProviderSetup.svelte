<script lang="ts">
  import { untrack } from 'svelte';
  import { ShieldCheck, KeyRound, ArrowRight, CheckCircle2, LoaderCircle } from '@lucide/svelte';
  import { request } from './client';
  import type { Desk } from './workspace.svelte';
  let {ws}:Desk=$props();
  const d=untrack(()=>ws.data!);
  const view=d.view!;
  type Result={
    authorized:boolean; payment:{kind:string;expires:number;ceiling_micros?:number}|null;
    allowance:{capacity:number;spent:number;outstanding:Record<string,unknown>};
    catalog:{provider:string;models:{id:string;images:boolean;context:number}[];
      limits:null|{authenticated:boolean;included:boolean;primary:number|null;secondary:number|null;resets_at:number|null}}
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
  let selected=$derived(list?.catalog.models.find(m=>m.id===model));
  let limits=$derived(list?.catalog.limits);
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
      model=list.catalog.models[0]?.id??'';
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
    if(!checked || !list || !selected || !roles.length)return;
    const skills=roles.filter(r=>r!=='visual'||selected?.images&&roles.includes('review'));
    const options={source:{provider,account},skills,model,approved_spec:d.spec_hash,
      included_limit:!list.authorized&&provider==='codex'?budget:0,overages_disabled:limited};
    await ws.act('setup_provider',{project:view.project,options},'Model assigned to '+view.spec.name,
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
      <label>Model<select required bind:value={model} onchange={()=>{roles=[];checked=false;}}>
        {#each list.catalog.models as m}<option value={m.id}>{m.id}</option>{/each}
      </select></label>
      <fieldset>
        <strong>Project roles</strong>
        {#each options as [key,label]}
          <label class="check"><input type="checkbox" value={key} bind:group={roles} disabled={key==='review'&&!trusted}/>{label}</label>
        {/each}
        {#if selected?.images && roles.includes('review')}
          <label class="check"><input type="checkbox" value="visual" bind:group={roles}/>Inspect screenshots from independent checks</label>
        {/if}
      </fieldset>
      {#if list.authorized && list.payment}
        <p>{list.allowance.spent} of {list.allowance.capacity} invocations used · {Object.keys(list.allowance.outstanding).length} pending. Authorization expires {new Date(list.payment.expires*1000).toLocaleString()}.</p>
        {#if list.payment.kind==='hard_cap'}<p class="warning">This uses an existing metered account. Its provider ceiling is {((list.payment.ceiling_micros??0)/1000000).toLocaleString(undefined,{style:'currency',currency:'USD',maximumFractionDigits:6})}.</p>{/if}
      {:else}
        <label>Included invocations over 24 hours<input required type="number" min="1" max="10000" step="1" bind:value={budget}/></label>
        <small>This allowance is shared across local Codex models and includes connection tests, retries and review. A task may require several invocations.</small>
        <label class="check"><input type="checkbox" required bind:checked={limited}/>I disabled paid overages and automatic purchases for this account.</label>
      {/if}
      <label class="check"><input type="checkbox" required bind:checked={checked}/>Allow this service to receive selected context and perform these roles for {view.spec.name}.</label>
      <small>{d.contribution.enabled?'Work can start immediately under this node’s contribution limits.':'Contributions are paused. Enable them separately in Control center when ready.'}</small>
      <div class="modal-actions">
        <button type="button" disabled={ws.working} onclick={()=>ws.close()}>Cancel</button>
        <button type="submit" class="primary" disabled={ws.working||!checked||!roles.length||!list.authorized&&!limited}>Assign model</button>
      </div>
    {:else if list}
      <p>The provider returned no supported models. You can use an eligible local worker.</p>
    {/if}
  {/if}
</form>
