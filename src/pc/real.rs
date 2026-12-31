//! This PC.

use super::card::Card;
use super::fans::{FanLights, Rainbow};
use super::{Effect, Hardware, Lamp, Part, Processor, helper};
use anyhow::Result;

#[derive(Default)]
pub struct Real {
    /// Looked for once. One that is not there does not come later.
    card: Option<Option<Card>>,
    helper: helper::Client,
    /// While the fans show one, which has to be sent all the time, and how it is set.
    rainbow: Option<(Rainbow, Lamp)>,
}

impl Real {
    fn card(&mut self) -> Result<&Card> {
        let card = self.card.get_or_insert_with(|| Card::open().ok());
        card.as_ref().ok_or_else(|| anyhow::anyhow!("ClickHub found no graphics card that it knows."))
    }
}

impl Hardware for Real {
    fn show(&mut self, lights: &[(Part, Lamp)]) -> Result<()> {
        match lights {
            [(Part::Fans, lamp)] => {
                self.rainbow = None;
                if lamp.effect == Effect::Rainbow {
                    self.rainbow = Some((Rainbow::start(*lamp)?, *lamp));
                    return Ok(());
                }
                FanLights::open()?.show(lamp)
            }
            on_card => self.card()?.show(on_card),
        }
    }

    fn rest(&mut self) {
        self.rainbow = None;
    }

    fn leave(&mut self) {
        if let Some((rainbow, lamp)) = self.rainbow.take() {
            drop(rainbow);
            let _ = FanLights::open().and_then(|f| f.show(&lamp));
        }
    }

    fn release_fans(&mut self) -> Result<()> {
        self.rainbow = None;
        FanLights::open()?.release()
    }

    fn rival(&mut self) -> bool {
        helper::rival().is_some()
    }

    fn processor(&mut self) -> Processor {
        self.helper.processor()
    }

    fn card_degrees(&mut self) -> Option<i32> {
        self.card().ok()?.degrees()
    }

    fn set_up(&mut self) -> Result<()> {
        self.helper.set_up()
    }

    fn close_rival(&mut self) -> Result<()> {
        self.helper.close_rival()
    }
}
