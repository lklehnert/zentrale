package agent

import (
	"github.com/lklehnert/zentrale/providers"
)

func responseCalls(calls ...providers.Call) providers.Result {
	wire := []map[string]any{}
	for _, call := range calls {
		wire = append(
			wire,
			map[string]any{
				"type":      "function_call",
				"call_id":   call.ID,
				"name":      call.Name,
				"arguments": JSON(call.Arguments),
			},
		)
	}

	return providers.Result{Calls: calls, Wire: JSON(wire), UsageKnown: true}
}
