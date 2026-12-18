// No external requests, OS credentials, accounts or execution grants.
// Only dashboard reads and a paused concurrency change use the temporary daemon.
import assert from 'node:assert/strict';

export function providerFixture(rpc){
  const account='codex-included';
  const source={provider:'codex',account};
  const models=[1,2,3,4].map(i=>({id:'sample-'+i,context:16384,images:i!==2}));
  const offer={fingerprint:'b'.repeat(64),eligible:models.slice(0,3).map(m=>m.id),
    blocked:{'sample-4':'Disabled on this device'},additions:3,remaining:128};
  const now=Math.floor(Date.now()/1000);
  const limits={authenticated:true,included:true,primary:19,secondary:86,resets_at:now+3600,
    secondary_resets_at:now+86400,primary_minutes:300,secondary_minutes:10080};
  const tokens={calls:4,input:240,output:80,unreported:1,since:now-720,updated:now-10};
  const allowance={capacity:20,spent:4,outstanding:{},reserve_percent:20,emergency_percent:5,
    estimated:false,reset:now+7200,cap_micros:0,billed_micros:0};
  const usage={tokens,subscription:{status:limits,at:now},fresh:true,routine:false,directed:true};
  const calls=[];
  let project,approved;
  let authorized=true;
  async function respond(request){
    switch(request.op){
      case 'portrait':return rpc(request);
      case 'status': {
        const data=await rpc(request);
        if(project){
          data.accounts[account]=allowance;
          data.account_usage={[account]:usage};
          data.bindings=models.slice(0,3).map(m=>({id:m.id,agent:m.id,provider:'codex',model:m.id,account,
            projects:[project],skills:['plan'],budget:false,directed_budget:true,disabled:false,benchmark:null}));
        }
        return data;
      }
      case 'contribute':{
        const actual=await rpc({op:'status'});
        assert(!actual.contribution.enabled&&!actual.bindings.length&&!Object.keys(actual.accounts).length);
        assert.equal(request.expected,actual.limits_hash);
        assert.equal(request.limits,null);
        assert.deepEqual(request.settings,{...actual.contribution,slots:3,
          provider_slots:{...actual.contribution.provider_slots,codex:2}});
        return rpc(request);
      }
      case 'account':
        assert.equal(request.account,account);
        return {allowance,usage,authorization:{provider:'codex',payment:{kind:'included',expires:now+7200}},
          model_usage:[{model:'sample-1',provider:'codex',tokens}],models:[],in_flight:[],
          remaining:{units:12},urgent:{units:15}};
      case 'billing_history':return [];
      case 'provider_models':{
        const {provider}=request.source;
        if(provider==='codex')assert.deepEqual(request.source,source);
        else {
          assert(['claude','cursor'].includes(provider));
          assert.equal(request.source.account,provider+'-test');
        }
        return {catalog:{provider,models,limits:provider==='codex'?limits:null},offer,introductions:['sample-1','sample-2'],
          allowance,routine_calls:12,authorized,payment:!authorized?null:provider==='claude'?
            {kind:'hard_cap',expires:now+7200,ceiling_micros:1000}:{kind:'included',expires:now+7200}};
      }
      case 'setup_provider':
        assert.equal(request.project,project);
        assert.equal(request.options.approved_spec,approved);
        if(request.options.source.provider==='codex')assert.deepEqual(request.options.source,source);
        calls.push(request.options);
        return {};
      default:throw Error('Unexpected command in offline provider exercise '+request.op);
    }
  }
  async function check({page,dialog,button,click,save,heading,navigate,capture,fit}){
    ({project}=await rpc({op:'create',spec:{version:1,name:'Sample',vision:'Write passenger notices.',
      allowed_providers:['local','codex','claude','cursor'],publish:false}}));
    approved=(await rpc({op:'status',project})).spec_hash;
    await page.reload();
    await heading('Organization');
    await navigate('Workforce');
    await page.getByText('0 / 3 connected',{exact:true}).waitFor();
    await click('Agent limits');
    assert.equal(await dialog().getByLabel('Enable background contributions').count(),0);
    assert.equal(await dialog().getByLabel('Codex agents',{exact:true}).inputValue(),'1');
    await dialog().getByLabel('Codex agents',{exact:true}).fill('2');
    await dialog().getByText(/Raise Concurrent jobs/).waitFor();
    await capture('provider-limits');
    await dialog().getByLabel('Concurrent jobs',{exact:true}).fill('3');
    assert.equal(await dialog().getByText(/Raise Concurrent jobs/).count(),0);
    await save('Save limits');
    const saved=await rpc({op:'status'});
    assert.equal(saved.contribution.provider_slots.codex,2);
    assert.equal(saved.contribution.slots,3);
    assert(!saved.contribution.enabled);
    await click('Connect provider');
    await dialog().getByRole('button',{name:'Codex',exact:true}).click();
    await click('Check connection and list models');
    const model=dialog().getByRole('combobox',{name:'Models'});
    assert.equal(await model.inputValue(),'');
    assert.equal(await model.getByRole('option').count(),4);
    assert.equal(await model.getByRole('option',{name:'sample-4'}).count(),0);
    await dialog().getByText(/2 new agents need an introduction/).waitFor();
    await dialog().getByText(/Up to 2 active agents for this provider/).waitFor();
    await capture('all-selection');
    await dialog().getByText('Review 3 agents').click();
    await dialog().locator('details').getByText('sample-3',{exact:true}).waitFor();
    assert(await button('Assign 3 models').isDisabled());
    await dialog().getByLabel('Review independently').check();
    await dialog().getByLabel(/Inspect screenshots/).check();
    await dialog().getByLabel(/Allow 3 models/).check();
    await capture('all-hosted');
    await page.setViewportSize({width:900,height:650});
    assert(await dialog().evaluate(el=>el.scrollWidth<=el.clientWidth&&el.querySelector('.modal-body').scrollWidth<=el.querySelector('.modal-body').clientWidth));
    await save('Assign 3 models');
    assert.equal(calls[0].approved_catalog,offer.fingerprint);
    assert.equal(calls[0].model,'');
    assert.equal(calls[0].included_limit,0);
    assert.deepEqual(calls[0].skills,['review','visual']);
    await click('Connect provider');
    await dialog().getByRole('button',{name:'Codex',exact:true}).click();
    await click('Check connection and list models');
    await model.selectOption('sample-2');
    await dialog().getByLabel('Review independently').check();
    assert.equal(await dialog().getByLabel(/Inspect screenshots/).count(),0);
    await dialog().getByLabel(/Allow 1 model/).check();
    await save('Assign model');
    assert.equal(calls[1].model,'sample-2');
    assert.equal(calls[1].approved_catalog,null);
    assert.equal(calls.length,2);
    // A new included account has a single, explicit cap, independent of the model count.
    authorized=false;
    await click('Connect provider');
    await dialog().getByRole('button',{name:'Codex',exact:true}).click();
    await click('Check connection and list models');
    await dialog().getByLabel('Plan work').check();
    await dialog().getByLabel(/Allow 3 models/).check();
    assert(await button('Assign 3 models').isDisabled());
    await dialog().getByLabel(/I disabled paid overages/).check();
    await dialog().getByText(/Up to 10 routine calls · 2 held/).waitFor();
    await dialog().getByText(/cannot refill these calls/).waitFor();
    await dialog().getByLabel(/Included invocations/).fill('1');
    await dialog().getByText(/Up to 1 routine call · 0 held/).waitFor();
    await dialog().getByText(/At most 1 can start/).waitFor();
    await dialog().getByLabel(/Included invocations/).fill('2');
    assert.equal(await dialog().getByText(/At most 1 can start/).count(),0);
    await save('Assign 3 models');
    assert.equal(calls[2].included_limit,2);
    assert.equal(calls[2].overages_disabled,true);
    for(const service of ['Claude','Cursor']){
      authorized=false;
      const provider=service.toLowerCase();
      const account=provider+'-test';
      await click('Connect provider');
      await dialog().getByRole('button',{name:service,exact:true}).click();
      await dialog().getByLabel('Account alias').fill(account);
      await click('Check connection and list models');
      await dialog().getByText(/no active authorization/).waitFor();
      assert.equal(await model.count(),0);
      authorized=true;
      await click('Refresh models');
      assert.equal(await model.inputValue(),'');
      if(service==='Claude')await dialog().getByText(/existing metered account/).waitFor();
      await dialog().getByLabel('Review independently').check();
      assert.equal(await dialog().getByLabel(/Inspect screenshots/).count(),service==='Claude'?1:0);
      await dialog().getByLabel(/Allow 3 models/).check();
      await save('Assign 3 models');
      const opts=calls.at(-1);
      assert.deepEqual(opts.source,{provider,account});
      assert.equal(opts.approved_catalog,offer.fingerprint);
      assert.equal(opts.included_limit,0);
      assert.equal(opts.overages_disabled,false);
    }
    assert.equal(calls.length,5);
    await navigate('Resources');
    await page.getByText('3 models · One shared allowance').waitFor();
    await page.getByText('86% used',{exact:true}).waitFor();
    await page.getByText('19% used',{exact:true}).waitFor();
    await page.getByText('No token count for 1 request',{exact:true}).waitFor();
    await fit();
    await click('Account history');
    await dialog().getByText(/Scheduled resets leave the device call limit unchanged/).waitFor();
    await capture('account-top');
    await dialog().getByText(/Tokens by model/).click();
    await dialog().getByText('240 in · 80 out',{exact:true}).waitFor();
    await capture('account-windows');
    const real=await rpc({op:'status',project});
    assert(!real.bindings.length&&!Object.keys(real.accounts).length&&!real.contribution.enabled);
    console.log('Verified three provider flows, all-model consent, individual roles, two subscription windows and shared tokens offline.');
  }
  return {respond,check};
}
