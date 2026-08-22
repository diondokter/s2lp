//! Low level register and interface definitions

use device_driver::FieldsetMetadata;
use embedded_hal::spi::{Operation, SpiDevice};

device_driver::compile!(
    options: "--rust-defmt-feature=defmt",
    manifest: "device.ddsl"
);

/// The SPI wrapper interface to the driver
#[derive(Debug)]
pub struct DeviceInterface<Spi> {
    pub(crate) spi: Spi,
}

impl<Spi> DeviceInterface<Spi> {
    /// Construct a new instance of the device.
    ///
    /// Spi mode 0, max 8 MHz
    pub(crate) const fn new(spi: Spi) -> Self {
        Self { spi }
    }
}

impl<Spi: SpiDevice> device_driver::RegisterInterfaceBase for DeviceInterface<Spi> {
    type Error = DeviceError<Spi::Error>;
    type AddressType = u8;
}

impl<Spi: SpiDevice> device_driver::RegisterInterface for DeviceInterface<Spi> {
    fn write_register(
        &mut self,
        address: Self::AddressType,
        data: &mut [u8],
        _metadata: &FieldsetMetadata,
    ) -> Result<(), Self::Error> {
        Ok(embedded_hal::spi::SpiDevice::transaction(
            &mut self.spi,
            &mut [
                Operation::Write(&[0b0000_0000, address]),
                Operation::Write(data),
            ],
        )?)
    }

    fn read_register(
        &mut self,
        address: Self::AddressType,
        data: &mut [u8],
        _metadata: &FieldsetMetadata,
    ) -> Result<(), Self::Error> {
        embedded_hal::spi::SpiDevice::transaction(
            &mut self.spi,
            &mut [
                Operation::Write(&[0b0000_0001, address]),
                Operation::Read(data),
            ],
        )?;

        Ok(())
    }
}

impl<Spi: SpiDevice> device_driver::CommandInterfaceBase for DeviceInterface<Spi> {
    type Error = DeviceError<Spi::Error>;
    type AddressType = u8;
}

impl<Spi: SpiDevice> device_driver::CommandInterface for DeviceInterface<Spi> {
    fn dispatch_command(
        &mut self,
        address: Self::AddressType,
        _input: &mut [u8],
        _input_metadata: &FieldsetMetadata,
        _output: &mut [u8],
        _output_metadata: &FieldsetMetadata,
    ) -> Result<(), Self::Error> {
        Ok(embedded_hal::spi::SpiDevice::transaction(
            &mut self.spi,
            &mut [Operation::Write(&[0b1000_0000, address])],
        )?)
    }
}

impl<Spi: SpiDevice> device_driver::BufferInterfaceBase for DeviceInterface<Spi> {
    type Error = DeviceError<Spi::Error>;
    type AddressType = u8;
}

impl<Spi: SpiDevice> device_driver::BufferInterface for DeviceInterface<Spi> {
    fn write(
        &mut self,
        address: Self::AddressType,
        buf: &[u8],
    ) -> Result<usize, DeviceError<Spi::Error>> {
        let tx_free_space = loop {
            let mut tx_fifo_status = [0];
            device_driver::RegisterInterface::read_register(
                self,
                0x8F,
                &mut tx_fifo_status,
                &FieldsetMetadata::DEFAULT,
            )?;
            let tx_fifo_status: TxFifoStatus = tx_fifo_status.into();

            let space = 128 - tx_fifo_status.n_elem_txfifo();

            if space > 0 {
                break space;
            }
        };

        let write_len = buf.len().min(tx_free_space as usize);

        embedded_hal::spi::SpiDevice::transaction(
            &mut self.spi,
            &mut [
                Operation::Write(&[0b0000_0000, address]),
                Operation::Write(&buf[..write_len]),
            ],
        )?;

        Ok(write_len)
    }

    fn read(
        &mut self,
        address: Self::AddressType,
        buf: &mut [u8],
    ) -> Result<usize, DeviceError<Spi::Error>> {
        let rx_available_space = loop {
            let mut rx_fifo_status = [0];
            device_driver::RegisterInterface::read_register(
                self,
                0x90,
                &mut rx_fifo_status,
                &FieldsetMetadata::DEFAULT,
            )?;
            let rx_fifo_status: RxFifoStatus = rx_fifo_status.into();

            if rx_fifo_status.n_elem_rxfifo() > 0 {
                break rx_fifo_status.n_elem_rxfifo();
            }
        };

        let read_len = buf.len().min(rx_available_space as usize);

        embedded_hal::spi::SpiDevice::transaction(
            &mut self.spi,
            &mut [
                Operation::Write(&[0b0000_0001, address]),
                Operation::Read(&mut buf[..read_len]),
            ],
        )?;

        Ok(read_len)
    }

    fn flush(&mut self, _address: Self::AddressType) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// Low level interface error that wraps the SPI error
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct DeviceError<Spi>(pub Spi);

impl<Spi> From<Spi> for DeviceError<Spi> {
    fn from(value: Spi) -> Self {
        Self(value)
    }
}

impl<Spi> core::ops::Deref for DeviceError<Spi> {
    type Target = Spi;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<Spi> core::ops::DerefMut for DeviceError<Spi> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl CrcMode {
    pub fn num_bytes(&self) -> usize {
        match self {
            CrcMode::NoCrc => 0,
            CrcMode::CrcPoly0X07 => 1,
            CrcMode::CrcPoly0X8005 => 2,
            CrcMode::CrcPoly0X1021 => 2,
            CrcMode::CrcPoly0X864Cbf => 3,
            CrcMode::CrcPoly0X04C011Bb7 => 4,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal_mock::eh1::spi;

    #[test]
    fn read_chip_id() {
        let mut spi_device = spi::Mock::new(&[
            spi::Transaction::transaction_start(),
            spi::Transaction::write_vec(vec![0x01, 0xF1]),
            spi::Transaction::read(0xC1),
            spi::Transaction::transaction_end(),
            spi::Transaction::transaction_start(),
            spi::Transaction::write_vec(vec![0x01, 0xF0]),
            spi::Transaction::read(0x03),
            spi::Transaction::transaction_end(),
        ]);
        let mut s2 = Device::new(DeviceInterface::new(&mut spi_device));

        let version = s2.device_info_0().read().unwrap().version();
        let partnum = s2.device_info_1().read().unwrap().partnum();

        println!("Version: {:X}, partnum: {:X}", version, partnum);
        assert_eq!(version, 0xC1);
        assert_eq!(partnum, 0x03);

        spi_device.done();
    }
}
