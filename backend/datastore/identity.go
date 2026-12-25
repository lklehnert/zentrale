package datastore

// InstallationIdentity survives service/host restarts and is shared by all
// connectors using this database. A different installation gets its own daemon.
func (i *Instance) InstallationIdentity() (string, string, error) {
	if i == nil || i.Closed() {
		return "", "", errClosed
	}
	i.identityOnce.Do(func() { i.identityID, i.identityToken, i.identityError = i.initializeInstallationIdentity() })
	return i.identityID, i.identityToken, i.identityError
}
