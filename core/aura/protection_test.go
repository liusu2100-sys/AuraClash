package aura

import (
	"context"
	"testing"

	"github.com/metacubex/mihomo/adapter"
	"github.com/metacubex/mihomo/adapter/outbound"
)

func TestProtectionRequiresIndependentMatchingUSEvidence(t *testing.T) {
	good := egressEvidence{"8.8.8.8", "US", "one"}
	if err := approveEgress(good, egressEvidence{"8.8.8.8", "US", "two"}); err != nil {
		t.Fatal(err)
	}
	for _, other := range []egressEvidence{
		{"8.8.8.8", "US", "one"},
		{"1.1.1.1", "US", "two"},
		{"8.8.8.8", "JP", "two"},
		{"8.8.8.8", "", "two"},
		{"invalid", "US", "two"},
	} {
		if err := approveEgress(good, other); err == nil {
			t.Fatalf("accepted unverified evidence: %+v", other)
		}
	}
	for _, ip := range []string{"127.0.0.1", "10.0.0.1", "198.18.0.1", "::1", "fc00::1"} {
		if err := approveEgress(egressEvidence{ip, "US", "one"}, egressEvidence{ip, "US", "two"}); err == nil {
			t.Fatalf("accepted non-public IP %s", ip)
		}
	}
}

func TestProtectionRejectsDirectBeforeNetwork(t *testing.T) {
	if _, err := verifyProtectedEgress(context.Background(), adapter.NewProxy(outbound.NewDirect())); err == nil {
		t.Fatal("DIRECT cannot be approved")
	}
}
