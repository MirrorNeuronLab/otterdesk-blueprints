//! Company packet and valuation policy for the VC assistant.
pub mod packets;
#[cfg(not(feature = "packets-only"))]
pub mod valuation;

#[cfg(all(target_arch = "wasm32", not(feature = "packets-only")))]
mod bindings {
    use super::{packets, valuation};
    wit_bindgen::generate!({ path: "../../wasm", world: "blueprint-policy", generate_all });
    use mirror_neuron::skills::scoring_framework;

    struct Policy;
    impl exports::mirror_neuron::blueprints::company_packets::Guest for Policy {
        fn build_queue(arguments: String) -> Result<String, String> {
            packets::queue(&arguments).map(|v| v.to_string())
        }
    }
    impl exports::mirror_neuron::blueprints::valuation::Guest for Policy {
        fn berkus(input: String) -> Result<String, String> {
            valuation::evaluate(&input, valuation::berkus)
        }
        fn scorecard(input: String) -> Result<String, String> {
            valuation::evaluate(&input, valuation::scorecard)
        }
        fn risk_factor(input: String) -> Result<String, String> {
            valuation::evaluate(&input, valuation::risk_factor)
        }
        fn venture_capital(input: String) -> Result<String, String> {
            valuation::evaluate(&input, valuation::venture_capital)
        }
        fn first_chicago(input: String) -> Result<String, String> {
            valuation::evaluate(&input, valuation::first_chicago)
        }
        fn comparables(input: String) -> Result<String, String> {
            valuation::evaluate(&input, valuation::comparables)
        }
        fn cost_to_duplicate(input: String) -> Result<String, String> {
            valuation::evaluate(&input, |facts| {
                let status = scoring_framework::evidence_status(
                    Some(&facts.value("ip_asset_facts", "score")?.to_string()),
                    None,
                )?;
                valuation::cost_to_duplicate(facts, &status)
            })
        }
    }
    export!(Policy);
}

#[cfg(all(target_arch = "wasm32", feature = "packets-only"))]
mod packet_component {
    wit_bindgen::generate!({path:"../../wasm", world:"packet-policy", generate_all});
    struct Packets;
    impl exports::mirror_neuron::blueprints::company_packets::Guest for Packets {
        fn build_queue(input: String) -> Result<String, String> {
            super::packets::queue(&input).map(|v| v.to_string())
        }
    }
    export!(Packets);
}
