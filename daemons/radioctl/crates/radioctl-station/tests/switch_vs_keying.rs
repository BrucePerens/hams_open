// Tests [@ANCHOR: radioctl_station_station_power_on]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn powering_on_an_amplifier_waits_for_a_command_that_is_keying() {
    let station = relay_station();
    let keying = radioctl_core::tx_switch::keying().await;
    let waited = tokio::time::timeout(
        Duration::from_millis(300),
        station.power_on(&radioctl_station::model::DeviceId("amp".into())),
    )
    .await;
    assert!(
        waited.is_err(),
        "powered an amplifier while keying through radioctl"
    );
    drop(keying);
    station
        .power_on(&radioctl_station::model::DeviceId("amp".into()))
        .await
        .expect("power on once keying is over");
}
