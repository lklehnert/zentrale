package agent

import (
	"github.com/lklehnert/zentrale/providers"
)

func responseCalls(calls ...providers.Call) providers.Result {
	return providers.Result{Calls: calls, UsageKnown: true}
}
