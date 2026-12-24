-- Day the company was opened, as in its CNPJ registration. Until the 13th month of activity, the
-- RBT12 is proportional to the months so far (LC 123, art. 18, § 2). NULL = not informed.
ALTER TABLE company ADD COLUMN activity_started_on date;
