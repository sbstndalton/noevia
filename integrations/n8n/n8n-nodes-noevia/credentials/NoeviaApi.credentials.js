'use strict';

class NoeviaApi {
  constructor() {
    this.name = 'noeviaApi';
    this.displayName = 'Noevia API';
    this.documentationUrl = '';
    this.properties = [
      {
        displayName: 'Base URL',
        name: 'baseUrl',
        type: 'string',
        default: 'http://web:8021',
        placeholder: 'http://web:8021',
        description: 'Address of the Noevia app server as reachable from n8n. No user name or password in the URL.',
      },
      {
        displayName: 'Token',
        name: 'token',
        type: 'string',
        typeOptions: { password: true },
        default: '',
        description: 'Device token from Noevia Settings. It is account-scoped.',
      },
    ];
  }
}

module.exports = { NoeviaApi };
