'use strict';
const client = require('../../lib/client.js');

const show = (resource, operation) => ({ show: { resource: [resource], operation: [operation] } });

class Noevia {
  constructor() {
    this.description = {
      displayName: 'Noevia',
      name: 'noevia',
      icon: 'file:noevia.svg',
      group: ['transform'],
      version: 1,
      subtitle: '={{$parameter["resource"] + ": " + $parameter["operation"]}}',
      description: 'Send a chat message, run the daily brief agent, or read a brain page',
      defaults: { name: 'Noevia' },
      inputs: ['main'],
      outputs: ['main'],
      credentials: [{ name: 'noeviaApi', required: true }],
      properties: [
        {
          displayName: 'Resource', name: 'resource', type: 'options', noDataExpression: true, default: 'chat',
          options: [
            { name: 'Chat', value: 'chat' },
            { name: 'Agent', value: 'agent' },
            { name: 'Brain', value: 'brain' },
          ],
        },
        {
          displayName: 'Operation', name: 'operation', type: 'options', noDataExpression: true, default: 'send',
          displayOptions: { show: { resource: ['chat'] } },
          options: [{ name: 'Send Message', value: 'send', action: 'Send a chat message' }],
        },
        {
          displayName: 'Operation', name: 'operation', type: 'options', noDataExpression: true, default: 'run',
          displayOptions: { show: { resource: ['agent'] } },
          options: [{ name: 'Run Task', value: 'run', action: 'Run the daily brief' }],
        },
        {
          displayName: 'Operation', name: 'operation', type: 'options', noDataExpression: true, default: 'read',
          displayOptions: { show: { resource: ['brain'] } },
          options: [{ name: 'Read Page', value: 'read', action: 'Read a brain page' }],
        },
        { displayName: 'Message', name: 'message', type: 'string', typeOptions: { rows: 4 }, default: '', required: true, displayOptions: show('chat', 'send') },
        { displayName: 'Space ID', name: 'spaceId', type: 'string', default: 'chat', displayOptions: show('chat', 'send'), description: 'Noevia space the message goes to' },
        {
          displayName: 'Task Kind', name: 'kind', type: 'options', default: 'brief', displayOptions: show('agent', 'run'),
          options: [{ name: 'Daily Brief', value: 'brief' }], description: 'The server only accepts the daily brief',
        },
        { displayName: 'Page Name', name: 'pageName', type: 'string', default: '', required: true, displayOptions: show('brain', 'read') },
        { displayName: 'Dry Run', name: 'dryRun', type: 'boolean', default: false, description: 'Whether to return the request that would be made (token redacted) without sending it' },
        { displayName: 'Timeout (Seconds)', name: 'timeoutSeconds', type: 'number', default: 60, typeOptions: { minValue: 1, maxValue: 300 } },
      ],
    };
  }

  async execute() {
    const items = this.getInputData();
    const out = [];
    const creds = await this.getCredentials('noeviaApi');
    const token = creds && creds.token ? String(creds.token) : '';
    for (let i = 0; i < items.length; i++) {
      try {
        const resource = this.getNodeParameter('resource', i);
        const operation = this.getNodeParameter('operation', i);
        const op = { 'chat:send': 'chat.send', 'agent:run': 'agent.run', 'brain:read': 'brain.read' }[resource + ':' + operation];
        if (!op) throw new client.NoeviaError('Operation not allowed.', 'bad_operation');
        const params = {};
        if (op === 'chat.send') { params.message = this.getNodeParameter('message', i); params.spaceId = this.getNodeParameter('spaceId', i); }
        if (op === 'brain.read') params.name = this.getNodeParameter('pageName', i);
        const result = await client.run(op, params, {
          baseUrl: creds.baseUrl,
          token,
          dryRun: this.getNodeParameter('dryRun', i, false),
          timeoutMs: Number(this.getNodeParameter('timeoutSeconds', i, 60)) * 1000,
        });
        out.push({ json: client.redactDeep(result, token), pairedItem: { item: i } });
      } catch (e) {
        const msg = client.redactString(e && e.message ? e.message : 'Noevia request failed', token);
        if (this.continueOnFail()) out.push({ json: { error: msg }, pairedItem: { item: i } });
        else throw new Error(msg);
      }
    }
    return [out];
  }
}

module.exports = { Noevia };
