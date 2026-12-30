#![no_std]

#[cfg(all(feature = "normal-power", feature = "low-power"))]
compile_error!("The `normal-power` and `low-power` features are mutually exclusive and cannot be enabled at the same time!");

use defmt::unwrap;
use embassy_stm32::exti::ExtiInput;
use embassy_stm32::gpio::{Input, Level, Output, Speed};
use embassy_stm32::mode::Async;
use embassy_stm32::spi::mode::Master;
use embassy_stm32::spi::{Config, Spi, MODE_0};
use embassy_stm32::time::Hertz;
use embassy_stm32::{bind_interrupts, dma, exti, peripherals, Peri};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::blocking_mutex::Mutex;
use embedded_hal_bus::spi::ExclusiveDevice;
use panic_probe as _;
use rtt_target::ChannelMode::NoBlockSkip;
use rtt_target::UpChannel;
use s2lp::states::Shutdown;
use s2lp::S2lp;
use static_cell::StaticCell;

bind_interrupts!(struct Irqs {
    EXTI0_1 => exti::InterruptHandler<embassy_stm32::interrupt::typelevel::EXTI0_1>;
    DMA1_CHANNEL1 => dma::InterruptHandler<peripherals::DMA1_CH1>;
    DMA1_CHANNEL2_3 => dma::InterruptHandler<peripherals::DMA1_CH2>;
});

pub fn init_board() -> Board {
    let p = init_chip();

    #[cfg(not(feature = "dk"))]
    let shutdown = Output::new(p.PA8, Level::Low, Speed::VeryHigh);
    #[cfg(feature = "dk")]
    let shutdown = Output::new(p.PD2, Level::Low, Speed::VeryHigh);
    let s2_gpio0 = ExtiInput::new(p.PA0, p.EXTI0, embassy_stm32::gpio::Pull::None, Irqs);
    let s2_gpio1 = Input::new(p.PA2, embassy_stm32::gpio::Pull::None);
    let s2_gpio2 = Input::new(p.PA3, embassy_stm32::gpio::Pull::None);
    let s2_gpio3 = Input::new(p.PA5, embassy_stm32::gpio::Pull::None);

    let mut spi_config = Config::default();
    spi_config.mode = MODE_0;
    spi_config.frequency = Hertz(8_000_000);

    let spi = Spi::new(
        p.SPI1, p.PB3, p.PA7, p.PA6, p.DMA1_CH1, p.DMA1_CH2, Irqs, spi_config,
    );
    let cs = Output::new(p.PA1, Level::High, Speed::VeryHigh);

    let spi_device = unwrap!(embedded_hal_bus::spi::ExclusiveDevice::new(
        spi,
        cs,
        embassy_time::Delay
    ));

    // Init the radio
    let s2 = s2lp::S2lp::new(
        spi_device,
        shutdown,
        s2_gpio0,
        s2lp::GpioNumber::Gpio0,
        embassy_time::Delay,
    );

    defmt::info!("Init done");

    Board {
        s2,
        s2_gpio1,
        s2_gpio2,
        s2_gpio3,
    }
}

pub fn init_board_lp() -> BoardLp {
    let p = init_chip();

    #[cfg(not(feature = "dk"))]
    let shutdown = Output::new(p.PA8, Level::Low, Speed::VeryHigh);
    #[cfg(feature = "dk")]
    let shutdown = Output::new(p.PD2, Level::Low, Speed::VeryHigh);
    let s2_gpio0 = ExtiInput::new(p.PA0, p.EXTI0, embassy_stm32::gpio::Pull::Down, Irqs);
    let s2_gpio1 = Input::new(p.PA2, embassy_stm32::gpio::Pull::None);
    let s2_gpio2 = Input::new(p.PA3, embassy_stm32::gpio::Pull::None);
    let s2_gpio3 = Input::new(p.PA5, embassy_stm32::gpio::Pull::None);

    let mut spi_config = Config::default();
    spi_config.mode = MODE_0;
    spi_config.frequency = Hertz(8_000_000);

    let spi = LpSpi {
        peri: p.SPI1,
        sck: p.PB3,
        miso: p.PA6,
        mosi: p.PA7,
        tx_dma: p.DMA1_CH1,
        rx_dma: p.DMA1_CH2,
        config: spi_config,
        cs: p.PA1,
    };

    defmt::info!("Init done");

    BoardLp {
        spi,
        sdn: shutdown,
        s2_gpio0,
        s2_gpio1,
        s2_gpio2,
        s2_gpio3,
    }
}

fn init_chip() -> embassy_stm32::Peripherals {
    let channels = rtt_target::rtt_init! {
        up: {
            0: {
                size: 1024,
                mode: NoBlockSkip,
                name: "defmt"
            }
            1: {
                size: 1024,
                mode: NoBlockSkip,
                name: "dd-trace"
            }
        }
    };

    rtt_target::set_defmt_channel(channels.up.0);
    static TRACE_LOGGER: StaticCell<RttTraceInterface> = StaticCell::new();
    unsafe {
        device_driver::trace::set_global_trace_interface_racy(TRACE_LOGGER.init(
            RttTraceInterface(Mutex::new(TraceWrite(channels.up.1)), Mutex::new(0)),
        ))
        .unwrap();
    }

    defmt::info!("Initializing microcontroller");

    // Init the chip
    let mut config = embassy_stm32::Config::default();
    {
        use embassy_stm32::rcc::*;
        config.rcc.hsi = true;
        config.rcc.pll = Some(Pll {
            source: PllSource::HSI, // 16 MHz
            prediv: PllPreDiv::DIV1,
            mul: PllMul::MUL7, // 16 * 7 = 112 MHz
            divp: None,
            divq: None,
            divr: Some(PllRDiv::DIV2), // 112 / 2 = 56 MHz
        });
        config.rcc.sys = Sysclk::PLL1_R;

        if cfg!(feature = "low-power") {
            // config.enable_debug_during_sleep = false;
        }
    }

    embassy_stm32::init(config)
}

pub struct Board {
    #[allow(clippy::type_complexity)]
    pub s2: S2lp<
        Shutdown,
        ExclusiveDevice<
            embassy_stm32::spi::Spi<'static, Async, Master>,
            Output<'static>,
            embassy_time::Delay,
        >,
        Output<'static>,
        ExtiInput<'static, Async>,
        embassy_time::Delay,
    >,
    pub s2_gpio1: Input<'static>,
    pub s2_gpio2: Input<'static>,
    pub s2_gpio3: Input<'static>,
}

pub struct BoardLp {
    pub spi: LpSpi,
    pub sdn: Output<'static>,
    pub s2_gpio0: ExtiInput<'static, Async>,
    pub s2_gpio1: Input<'static>,
    pub s2_gpio2: Input<'static>,
    pub s2_gpio3: Input<'static>,
}

pub struct LpSpi {
    peri: Peri<'static, embassy_stm32::peripherals::SPI1>,
    sck: Peri<'static, embassy_stm32::peripherals::PB3>,
    miso: Peri<'static, embassy_stm32::peripherals::PA6>,
    mosi: Peri<'static, embassy_stm32::peripherals::PA7>,
    tx_dma: Peri<'static, embassy_stm32::peripherals::DMA1_CH1>,
    rx_dma: Peri<'static, embassy_stm32::peripherals::DMA1_CH2>,
    config: embassy_stm32::spi::Config,
    cs: Peri<'static, embassy_stm32::peripherals::PA1>,
}

impl LpSpi {
    pub fn get_spi(
        &mut self,
    ) -> ExclusiveDevice<Spi<'_, Async, Master>, Output<'_>, embassy_time::Delay> {
        ExclusiveDevice::new(
            Spi::new(
                self.peri.reborrow(),
                self.sck.reborrow(),
                self.mosi.reborrow(),
                self.miso.reborrow(),
                self.tx_dma.reborrow(),
                self.rx_dma.reborrow(),
                Irqs,
                self.config,
            ),
            Output::new(self.cs.reborrow(), Level::High, Speed::VeryHigh),
            embassy_time::Delay,
        )
        .unwrap()
    }
}

struct RttTraceInterface(Mutex<NoopRawMutex, TraceWrite>, Mutex<NoopRawMutex, u8>);

impl device_driver::trace::TraceInterface for RttTraceInterface {
    fn with_writer(&self, f: &mut dyn FnMut(&mut dyn device_driver::trace::Write)) {
        self.0.lock(|writer| f(writer));
    }

    fn timestamp(&self) -> Option<u64> {
        Some(embassy_time::Instant::now().as_micros())
    }

    fn next_id(&self) -> u8 {
        self.1.lock(|id| {
            let current = *id;
            *id = id.wrapping_add(1);
            current
        })
    }
}

struct TraceWrite(UpChannel);
impl device_driver::trace::Write for TraceWrite {
    fn write(&mut self, buf: &[u8]) {
        self.0.write(buf);
    }
}
