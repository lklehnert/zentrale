package agent

import (
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"slices"
	"strings"

	"github.com/lklehnert/zentrale/auth"
	"github.com/lklehnert/zentrale/mailbox"
)

const shortChatEmailCredential = "short_chat_email_mailbox"

type ShortChatEmailAlias struct {
	Address  string `json:"address"`
	Username string `json:"username"`
}

type ShortChatEmailSettings struct {
	Enabled         bool                  `json:"enabled"`
	Protocol        string                `json:"protocol"`
	Endpoint        string                `json:"endpoint"`
	Folder          string                `json:"folder"`
	Username        string                `json:"username"`
	PasswordSet     bool                  `json:"passwordSet"`
	AuthService     string                `json:"authService"`
	AllowedDomains  []string              `json:"allowedDomains"`
	AliasesOnly     bool                  `json:"aliasesOnly"`
	Aliases         []ShortChatEmailAlias `json:"aliases"`
	SMTP            string                `json:"smtp"`
	SMTPSecurity    string                `json:"smtpSecurity"`
	SMTPUsername    string                `json:"smtpUsername"`
	SMTPPasswordSet bool                  `json:"smtpPasswordSet"`
	From            string                `json:"from"`
}

type shortChatEmailConfig struct {
	ShortChatEmailSettings
	Password, SMTPPassword, Revision string
}

func (c shortChatEmailConfig) transport() mailbox.Config {
	return mailbox.Config{
		Protocol: c.Protocol, Endpoint: c.Endpoint, Folder: c.Folder, Username: c.Username, Password: c.Password,
		AuthService: c.AuthService, SMTP: c.SMTP, SMTPSecurity: c.SMTPSecurity, SMTPUsername: c.SMTPUsername,
		SMTPPassword: c.SMTPPassword, From: c.From,
	}
}

func (c shortChatEmailConfig) scope() string {
	return shortChatEmailDigest(c.Protocol, c.Endpoint, c.Username, c.Folder)
}

func shortChatEmailDigest(values ...string) string {
	sum := sha256.Sum256([]byte(strings.Join(values, "\x00")))
	return hex.EncodeToString(sum[:])
}

func (c shortChatEmailConfig) usernameFor(address string) string {
	local, domain, ok := mailbox.Address(address)
	if !ok || !slices.Contains(c.AllowedDomains, domain) || strings.EqualFold(address, c.From) {
		return ""
	}
	for _, alias := range c.Aliases {
		if strings.EqualFold(alias.Address, address) {
			return alias.Username
		}
	}
	if c.AliasesOnly {
		return ""
	}
	username, _ := auth.NormalizeUsername(local)
	return username
}

func (engine *Engine) shortChatEmailConfig() (shortChatEmailConfig, error) {
	config := shortChatEmailConfig{ShortChatEmailSettings: ShortChatEmailSettings{
		Protocol: "imap", SMTPSecurity: "starttls",
	}}
	data, err := engine.Store.Credential(shortChatEmailCredential)
	if errors.Is(err, sql.ErrNoRows) {
		return config, nil
	}
	if err != nil {
		return config, err
	}
	err = json.Unmarshal(data, &config)
	return config, err
}

func (engine *Engine) ShortChatEmailSettings() (ShortChatEmailSettings, error) {
	config, err := engine.shortChatEmailConfig()
	settings := config.ShortChatEmailSettings
	settings.PasswordSet = config.Password != ""
	settings.SMTPPasswordSet = config.SMTPPassword != ""
	return settings, err
}

// Blank password inputs retain the private credential only for the same server
// and principal. An explicitly empty password clears it.
func (engine *Engine) SaveShortChatEmailSettings(settings ShortChatEmailSettings, password, smtpPassword *string) (ShortChatEmailSettings, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	current, err := engine.shortChatEmailConfig()
	if err != nil {
		return settings, err
	}
	settings.Endpoint = strings.TrimSpace(settings.Endpoint)
	settings.Folder = strings.TrimSpace(settings.Folder)
	settings.Username = strings.TrimSpace(settings.Username)
	settings.AuthService = strings.TrimSpace(settings.AuthService)
	settings.SMTP = strings.TrimSpace(settings.SMTP)
	settings.SMTPUsername = strings.TrimSpace(settings.SMTPUsername)
	settings.From = strings.TrimSpace(settings.From)
	if settings.Protocol == "pop3" || settings.Protocol == "imap" && strings.EqualFold(settings.Folder, "inbox") {
		settings.Folder = ""
	}
	if len(settings.AllowedDomains) > 250 || len(settings.Aliases) > 1000 {
		return settings, errors.New("too many mail domains or sender mappings")
	}
	domains := make([]string, 0, len(settings.AllowedDomains))
	for _, value := range settings.AllowedDomains {
		domain := mailbox.SenderDomain(strings.TrimSpace(value))
		if domain == "" {
			return settings, errors.New("enter exact sender domains, one per line")
		}
		if !slices.Contains(domains, domain) {
			domains = append(domains, domain)
		}
	}
	settings.AllowedDomains = domains
	seen := map[string]bool{}
	for i, alias := range settings.Aliases {
		alias.Address = strings.ToLower(strings.TrimSpace(alias.Address))
		_, domain, ok := mailbox.Address(alias.Address)
		username, err := auth.NormalizeUsername(alias.Username)
		if !ok || err != nil || !slices.Contains(domains, domain) || seen[alias.Address] {
			return settings, errors.New("each sender mapping needs a unique address in an allowed domain and a valid username")
		}
		alias.Username = username
		seen[alias.Address] = true
		settings.Aliases[i] = alias
	}
	config := shortChatEmailConfig{ShortChatEmailSettings: settings, Revision: NewID()}
	if password != nil {
		config.Password = *password
	} else if settings.Protocol == current.Protocol && settings.Endpoint == current.Endpoint && settings.Username == current.Username {
		config.Password = current.Password
	}
	if smtpPassword != nil {
		config.SMTPPassword = *smtpPassword
	} else if settings.SMTP == current.SMTP && settings.SMTPSecurity == current.SMTPSecurity && settings.SMTPUsername == current.SMTPUsername {
		config.SMTPPassword = current.SMTPPassword
	}
	if config.Enabled {
		if len(domains) == 0 || config.AliasesOnly && len(config.Aliases) == 0 {
			return settings, errors.New("enable mail only with allowed sender domains and any required sender mappings")
		}
		if err := config.transport().Validate(); err != nil {
			return settings, err
		}
	}
	config.PasswordSet = config.Password != ""
	config.SMTPPasswordSet = config.SMTPPassword != ""
	data, err := json.Marshal(config)
	if err != nil {
		return settings, err
	}
	if err := engine.Store.SetCredential(shortChatEmailCredential, data); err != nil {
		return settings, err
	}
	select {
	case engine.shortChatEmailWake <- struct{}{}:
	default:
	}
	engine.Emit("short_chat_email_settings", "", nil)
	return config.ShortChatEmailSettings, nil
}
